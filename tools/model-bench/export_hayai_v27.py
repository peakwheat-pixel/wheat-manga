"""导出 JustANormalTinkerer/hayai-ocr-v2.7-supernova 为 ONNX 并自检 PyTorch vs ORT 数值一致性。"""

import hashlib
import json
import math
import os
import pathlib
import shutil
import sys

import numpy as np
import onnx
import onnxruntime as ort
import torch
import torch.nn as nn
import torch.nn.functional as F
from huggingface_hub import hf_hub_download
from onnx import TensorProto, helper, numpy_helper
from tokenizers import Tokenizer
from transformers import AutoModel

REPO_ID = "JustANormalTinkerer/hayai-ocr-v2.7-supernova"
APPDATA_ROOT = pathlib.Path(os.environ.get("APPDATA") or (pathlib.Path.home() / "AppData/Roaming"))
DEFAULT_OUT = pathlib.Path(os.environ.get("NEW_MANGA_MODELS_DIR") or (APPDATA_ROOT / "NewMangaV2/models")) / "ocr/hayai-v2.7-onnx"


def _rms(x: torch.Tensor, weight: torch.Tensor, eps: float = 1e-6) -> torch.Tensor:
    xf = x.float()
    return (xf * torch.rsqrt(xf.pow(2).mean(-1, keepdim=True) + eps) * weight.float()).to(x.dtype)


def _pad_to_even_spatial(t: torch.Tensor, hp: torch.Tensor, wp: torch.Tensor):
    ho = torch.div(hp + 1, 2, rounding_mode="floor")
    wo = torch.div(wp + 1, 2, rounding_mode="floor")
    c = t.size(-1)
    g = t.view(1, hp, wp, c)
    g = torch.cat([g, g[:, -1:, :, :]], dim=1)
    g = torch.cat([g, g[:, :, -1:, :]], dim=2)
    return g[:, : ho * 2, : wo * 2, :], ho, wo


def _aa_bilinear_1d(in_size: int, out_size: torch.Tensor) -> torch.Tensor:
    out_f = out_size.float()
    scale = float(in_size) / out_f
    support = torch.clamp(scale, min=1.0)
    centers = (torch.arange(out_size, dtype=torch.float32, device=out_size.device) + 0.5) * scale - 0.5
    src = torch.arange(in_size, dtype=torch.float32, device=out_size.device)
    w = torch.clamp(1.0 - torch.abs(centers[:, None] - src[None, :]) / support, min=0.0)
    return w / torch.clamp(w.sum(dim=-1, keepdim=True), min=1e-8)


class VisionCore(nn.Module):
    """封装 PosEmbed 抗锯齿插值 + Vision Encoder + 2x2 Replicate-Pad Unshuffle + DWConv + VisualCausalFlow + DepthFusion。"""

    def __init__(self, model: nn.Module):
        super().__init__()
        self.vm = model.vision_encoder.vision_model if hasattr(model.vision_encoder, "vision_model") else model.vision_encoder
        self.proj = model.decoder.projector
        self.df = model.decoder.depth_fusion
        pe = self.vm.embeddings.position_embedding.weight.detach().float()
        side = int(round(pe.shape[0] ** 0.5))
        self.pos_side = side
        self.register_buffer("pos_grid", pe.reshape(side, side, 768).permute(2, 0, 1).contiguous())

    def forward(self, pixel_values: torch.Tensor, grid: torch.Tensor):
        hp, wp = grid[0], grid[1]
        wy = _aa_bilinear_1d(self.pos_side, hp)
        wx = _aa_bilinear_1d(self.pos_side, wp)
        tmp = torch.matmul(self.pos_grid, wx.t())
        pos = torch.matmul(wy.unsqueeze(0), tmp).reshape(768, hp * wp).t().unsqueeze(0)
        x = self.vm.embeddings.patch_embedding(pixel_values) + pos
        states_12 = [x]
        for idx, ly in enumerate(self.vm.encoder.layers):
            res = ly(x, attention_mask=None)
            x = res[0] if isinstance(res, tuple) else res
            if idx < 11:
                states_12.append(x)
        last_hidden = self.vm.post_layernorm(x)

        g_even, ho, wo = _pad_to_even_spatial(last_hidden, hp, wp)
        m_vis = ho * wo
        tokens_3072 = g_even.reshape(1, ho, 2, wo, 2, 768).permute(0, 1, 3, 5, 2, 4).reshape(1, m_vis, 3072)

        h = self.proj.mlp(self.proj.norm(tokens_3072))
        h_2d = h.view(1, ho, wo, 512).permute(0, 3, 1, 2)
        h_pad = F.pad(h_2d, (1, 1, 1, 1), mode="replicate")
        dw_w = self.proj.dw_weight.t().contiguous().view(512, 1, 3, 3)
        h_dw = F.conv2d(h_pad, dw_w, bias=self.proj.dw_bias, groups=512).permute(0, 2, 3, 1).reshape(1, m_vis, 512)
        h = h + h_dw

        # VisualCausalFlow（4头水平因果 + 4头竖排因果）
        cf = self.proj.causal_flow
        h_cf = _rms(h, cf.norm.weight, cf.norm.eps)
        q, k, v = F.linear(h_cf, cf.wqkv.weight).view(1, m_vis, 3, 8, 64).permute(2, 0, 3, 1, 4).unbind(0)
        p = torch.arange(m_vis, device=h.device, dtype=torch.long)
        horiz = p[:, None] >= p[None, :]
        oy = torch.div(p, wo, rounding_mode="floor")
        ox = p % wo
        v_rank = (wo - 1 - ox) * ho + oy
        vert = v_rank[:, None] >= v_rank[None, :]
        dual = torch.cat([horiz[None, None].expand(1, 4, m_vis, m_vis), vert[None, None].expand(1, 4, m_vis, m_vis)], dim=1)
        att_mask = torch.where(dual, torch.zeros((), dtype=h.dtype, device=h.device), torch.full((), float("-inf"), dtype=h.dtype, device=h.device))
        att = torch.matmul(q, k.transpose(-1, -2)) / 8.0 + att_mask
        ctx = torch.matmul(att.softmax(-1), v).transpose(1, 2).reshape(1, m_vis, 512)
        vis_emb = _rms(h + F.linear(ctx, cf.wo.weight) * cf.flow_gate, self.proj.out_norm.weight, self.proj.out_norm.eps)

        # StaticDepthFusion
        normed_list = []
        for idx, s in enumerate(states_12):
            se, _, _ = _pad_to_even_spatial(s, hp, wp)
            pooled = se.reshape(1, ho, 2, wo, 2, 768).mean(dim=(2, 4)).reshape(1, m_vis, 768)
            normed_list.append(_rms(pooled, self.df.norms[idx].weight, self.df.norms[idx].eps))
        p_stack = F.linear(torch.stack(normed_list, dim=0), self.df.wo.weight)
        alpha = self.df.depth_logits.float().softmax(dim=-1).to(p_stack.dtype)
        depth_res = torch.einsum("jl,lbnd->jbnd", alpha, p_stack) * self.df.gamma[:, None, None, :]
        return vis_emb, depth_res


def _rope(x: torch.Tensor, cos: torch.Tensor, sin: torch.Tensor) -> torch.Tensor:
    x0, x1 = x[..., 0::2], x[..., 1::2]
    c, s = cos.unsqueeze(2), sin.unsqueeze(2)
    return torch.stack([x0 * c - x1 * s, x0 * s + x1 * c], dim=-1).flatten(-2)


class DecoderV27(nn.Module):
    """Hayai v2.7 12层 GQA 解码器（含逐层 depth_res 残差注入与 SwiGLU + KV-Cache）。"""

    def __init__(self, dec: nn.Module):
        super().__init__()
        self.dec = dec

    def forward(self, vision, depth_res, tokens, cos, sin, mask, past):
        x = torch.cat([vision, self.dec.token_embeddings(tokens)], dim=1)
        t_len = tokens.size(1)
        presents = []
        for i, layer in enumerate(self.dec.layers):
            x = x + F.pad(depth_res[i], (0, 0, 0, t_len))
            b, s, _ = x.shape
            h = _rms(x, layer.attn_norm.weight, layer.attn_norm.eps)
            at = layer.attn
            q = _rms(at.w_q(h).view(b, s, 8, 64), at.q_norm.weight, at.q_norm.eps)
            k = _rms(at.w_k(h).view(b, s, 2, 64), at.k_norm.weight, at.k_norm.eps)
            v = at.w_v(h).view(b, s, 2, 64)
            q, k = _rope(q, cos, sin), _rope(k, cos, sin)
            k, v = torch.cat([past[2 * i], k.transpose(1, 2)], dim=2), torch.cat([past[2 * i + 1], v.transpose(1, 2)], dim=2)
            kr, vr = k.repeat_interleave(4, dim=1), v.repeat_interleave(4, dim=1)
            att = torch.matmul(q.transpose(1, 2), kr.transpose(-1, -2)) / 8.0 + mask
            ctx = torch.matmul(att.softmax(-1), vr).transpose(1, 2).reshape(b, s, 512)
            x = x + at.w_o(ctx) * layer.attn_res_scale
            hf = _rms(x, layer.ffn_norm.weight, layer.ffn_norm.eps)
            ffn = layer.ffn.w_down(F.silu(layer.ffn.w_gate(hf)) * layer.ffn.w_up(hf))
            x = x + ffn * layer.ffn_res_scale
            presents += [k, v]
        logits = self.dec.output_head(_rms(x[:, -1], self.dec.final_norm.weight, self.dec.final_norm.eps))
        return logits, torch.stack(presents)


def verify_parity(pt_model: nn.Module, out_dir: pathlib.Path) -> None:
    tok = Tokenizer.from_file(str(out_dir / "hayai-ocr-tokenizer.json"))
    v_sess = ort.InferenceSession(str(out_dir / "hayai-ocr-vision.onnx"), providers=["CPUExecutionProvider"])
    d_sess = ort.InferenceSession(str(out_dir / "hayai-ocr-decoder.onnx"), providers=["CPUExecutionProvider"])
    # 奇数网格 5x7 自检
    hp, wp = 5, 7
    pix = np.random.RandomState(42).uniform(-1.0, 1.0, (1, hp * wp, 768)).astype(np.float32)
    vis_emb, depth_res = v_sess.run(None, {"grid": np.array([hp, wp], np.int64), "pixel_values": pix})
    ho, wo = (hp + 1) // 2, (wp + 1) // 2
    assert vis_emb.shape == (1, ho * wo, 512) and depth_res.shape == (12, 1, ho * wo, 512)

    m_vis = ho * wo
    inv = np.array([1.0 / (10000.0 ** (2 * k / 32.0)) for k in range(16)], dtype=np.float32)
    ys, xs = np.divmod(np.arange(m_vis, dtype=np.float32), wo)
    vis_ang = np.concatenate([ys[:, None] * inv, xs[:, None] * inv], axis=1)
    bos_ang = np.concatenate([64.0 * inv, 64.0 * inv], axis=0)[None]
    ang = np.concatenate([vis_ang, bos_ang], axis=0)[None]
    mask = np.zeros((1, 1, m_vis + 1, m_vis + 1), dtype=np.float32)
    mask[:, :, :m_vis, m_vis:] = -np.inf
    logits, _ = d_sess.run(None, {
        "vision": vis_emb, "depth_res": depth_res, "tokens": np.array([[16001]], np.int64),
        "cos": np.cos(ang), "sin": np.sin(ang), "mask": mask, "past": np.zeros((24, 1, 2, 0, 64), np.float32),
    })

    # 与 PyTorch 原版前向 logits 数值对比
    with torch.no_grad():
        pm = torch.ones((1, hp * wp), dtype=torch.bool)
        ss = torch.tensor([[hp, wp]], dtype=torch.long)
        res = pt_model(torch.from_numpy(pix), pm, ss, torch.tensor([[16001]], dtype=torch.long))
        pt_logits = res[0] if isinstance(res, tuple) else getattr(res, "logits", res)
        pt_last = pt_logits[:, -1] if pt_logits.ndim == 3 else pt_logits
        diff = float(np.max(np.abs(logits - pt_last.cpu().numpy())))
        print(f"ORT_VS_PYTORCH_PREFILL_MAX_DIFF={diff:.6f}, tok_vocab={tok.get_vocab_size()}")
        assert diff < 1e-3, f"Prefill logits 偏差过大: {diff}"

    # 验证自回归贪婪解码一致性
    from PIL import Image, ImageDraw
    img = Image.new("RGB", (240, 80), (255, 255, 255))
    ImageDraw.Draw(img).text((12, 24), "Hello 123!", fill=(0, 0, 0))
    from transformers import AutoImageProcessor
    ip = AutoImageProcessor.from_pretrained(REPO_ID, trust_remote_code=True)
    feat = ip(img, max_patches=384, return_tensors="pt")
    pix_r = feat["pixel_values"].float().numpy()
    hp_r, wp_r = int(feat["spatial_shapes"][0, 0]), int(feat["spatial_shapes"][0, 1])
    pix_r = pix_r[:, : hp_r * wp_r]
    pt_ids = pt_model._reference_generate(
        feat["pixel_values"].float(), feat["pixel_attention_mask"], feat["spatial_shapes"], 16001, 16002, 16000, 32, torch.device("cpu")
    )[0].tolist()
    pt_gen = [i for i in pt_ids[1:] if i not in (16000, 16002)]
    ve, dr = v_sess.run(None, {"grid": np.array([hp_r, wp_r], np.int64), "pixel_values": pix_r})
    ho_r, wo_r = (hp_r + 1) // 2, (wp_r + 1) // 2
    mv = ho_r * wo_r
    ys_r, xs_r = np.divmod(np.arange(mv, dtype=np.float32), wo_r)
    ang_r = np.concatenate([np.concatenate([ys_r[:, None] * inv, xs_r[:, None] * inv], axis=1), bos_ang], axis=0)[None]
    mk = np.zeros((1, 1, mv + 1, mv + 1), dtype=np.float32)
    mk[:, :, :mv, mv:] = -np.inf
    lg, past = d_sess.run(None, {
        "vision": ve, "depth_res": dr, "tokens": np.array([[16001]], np.int64),
        "cos": np.cos(ang_r), "sin": np.sin(ang_r), "mask": mk, "past": np.zeros((24, 1, 2, 0, 64), np.float32),
    })
    ort_gen = []
    nxt = int(np.argmax(lg[0]))
    for step in range(1, 32):
        if nxt in (16000, 16002):
            break
        ort_gen.append(nxt)
        t_ang = np.concatenate([(64.0 + step) * inv, (64.0 + step) * inv])[None, None]
        kv_len = past.shape[3]
        lg, past = d_sess.run(None, {
            "vision": np.zeros((1, 0, 512), np.float32), "depth_res": np.zeros((12, 1, 0, 512), np.float32),
            "tokens": np.array([[nxt]], np.int64), "cos": np.cos(t_ang), "sin": np.sin(t_ang),
            "mask": np.zeros((1, 1, 1, kv_len + 1), np.float32), "past": past,
        })
        nxt = int(np.argmax(lg[0]))
    print(f"GREEDY_DECODE_PARITY pt={tok.decode(pt_gen)!r} ort={tok.decode(ort_gen)!r}")
    assert pt_gen == ort_gen, f"贪婪解码 token 不一致: {pt_gen} vs {ort_gen}"


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    verify_only = "--verify-only" in sys.argv
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    out_dir = pathlib.Path(args[0]) if args else DEFAULT_OUT
    out_dir.mkdir(parents=True, exist_ok=True)
    model = AutoModel.from_pretrained(REPO_ID, trust_remote_code=True).eval().float().requires_grad_(False)
    tok_src = hf_hub_download(REPO_ID, "tokenizer.json")
    shutil.copyfile(tok_src, out_dir / "hayai-ocr-tokenizer.json")

    if not (verify_only and (out_dir / "hayai-ocr-vision.onnx").exists() and (out_dir / "hayai-ocr-decoder.onnx").exists()):
        with torch.no_grad():
            hp, wp = 5, 7
            torch.onnx.export(
                VisionCore(model),
                (torch.randn(1, hp * wp, 768), torch.tensor([hp, wp], dtype=torch.long)),
                str(out_dir / "hayai-ocr-vision.onnx"),
                input_names=["pixel_values", "grid"],
                output_names=["vis_emb", "depth_res"],
                dynamic_axes={"pixel_values": {1: "N"}, "vis_emb": {1: "M"}, "depth_res": {2: "M"}},
                opset_version=18, dynamo=False,
            )
            m, t, l_len = 12, 1, 3
            torch.onnx.export(
                DecoderV27(model.decoder),
                (torch.randn(1, m, 512), torch.randn(12, 1, m, 512), torch.tensor([[16001]]),
                 torch.randn(1, m + t, 32), torch.randn(1, m + t, 32),
                 torch.zeros(1, 1, m + t, l_len + m + t), torch.randn(24, 1, 2, l_len, 64)),
                str(out_dir / "hayai-ocr-decoder.onnx"),
                input_names=["vision", "depth_res", "tokens", "cos", "sin", "mask", "past"],
                output_names=["logits", "present"],
                dynamic_axes={"vision": {1: "M"}, "depth_res": {2: "M"}, "tokens": {1: "T"},
                              "cos": {1: "S"}, "sin": {1: "S"}, "mask": {2: "S", 3: "LS"}, "past": {3: "L"}, "present": {3: "LS"}},
                opset_version=18, dynamo=False,
            )

    verify_parity(model, out_dir)
    manifest = {
        "id": "hayai-v2.7-onnx",
        "name": "Hayai OCR v2.7 Supernova (ONNX)",
        "task": "ocr", "backend": "ort", "arch": "hayai_v2_7",
        "languages": ["ja", "ko", "zh", "en"],
        "files": [
            {"role": "vision", "path": "hayai-ocr-vision.onnx", "sha256": sha256_file(out_dir / "hayai-ocr-vision.onnx")},
            {"role": "decoder", "path": "hayai-ocr-decoder.onnx", "sha256": sha256_file(out_dir / "hayai-ocr-decoder.onnx")},
            {"role": "tokenizer", "path": "hayai-ocr-tokenizer.json"},
        ],
        "input": {"max_patches": 384, "min_patches": 64},
        "defaults": {"max_new_tokens": 256, "text_rope_offset": 64.0},
    }
    (out_dir / "model.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print("EXPORT_HAYAI_V27_DONE")


if __name__ == "__main__":
    main()
