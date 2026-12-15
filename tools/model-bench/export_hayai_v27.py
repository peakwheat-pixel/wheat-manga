"""导出 JustANormalTinkerer/hayai-ocr-v2.7-supernova 为动态 Batch ONNX 并自检 PyTorch vs ORT 数值与批处理一致性。"""

import hashlib
import json
import os
import pathlib
import shutil
import sys

import numpy as np
import onnxruntime as ort
import torch
import torch.nn as nn
import torch.nn.functional as F
from huggingface_hub import hf_hub_download
from tokenizers import Tokenizer
from transformers import AutoImageProcessor, AutoModel

REPO_ID = "JustANormalTinkerer/hayai-ocr-v2.7-supernova"
HAYAI_REVISION = os.environ.get("HAYAI_REVISION", "90fc61482c33858ee9ea227cd797f6fdff33345c")
APPDATA_ROOT = pathlib.Path(os.environ.get("APPDATA") or (pathlib.Path.home() / "AppData/Roaming"))
DEFAULT_OUT = pathlib.Path(
    os.environ.get("NEW_MANGA_MODELS_DIR")
    or (APPDATA_ROOT / "wheat-translator/models" if (APPDATA_ROOT / "wheat-translator/models").exists() else APPDATA_ROOT / "NewMangaV2/models")
) / "ocr/hayai-v2.7-onnx"


def _rms(x: torch.Tensor, weight: torch.Tensor, eps: float = 1e-6) -> torch.Tensor:
    xf = x.float()
    return (xf * torch.rsqrt(xf.pow(2).mean(-1, keepdim=True) + eps) * weight.float()).to(x.dtype)


def _pad_to_even_spatial(t: torch.Tensor, hp: torch.Tensor, wp: torch.Tensor):
    ho, wo = torch.div(hp + 1, 2, rounding_mode="floor"), torch.div(wp + 1, 2, rounding_mode="floor")
    g = t.view(t.size(0), hp, wp, t.size(-1))
    g = torch.cat([g, g[:, -1:, :, :]], dim=1)
    return torch.cat([g, g[:, :, -1:, :]], dim=2)[:, : ho * 2, : wo * 2, :], ho, wo

def _aa_bilinear_1d(in_size: int, out_size: torch.Tensor) -> torch.Tensor:
    scale = float(in_size) / out_size.float()
    centers = (torch.arange(out_size, dtype=torch.float32, device=out_size.device) + 0.5) * scale - 0.5
    src = torch.arange(in_size, dtype=torch.float32, device=out_size.device)
    w = torch.clamp(1.0 - torch.abs(centers[:, None] - src[None, :]) / torch.clamp(scale, min=1.0), min=0.0)
    return w / torch.clamp(w.sum(dim=-1, keepdim=True), min=1e-8)


class VisionCore(nn.Module):
    """封装 PosEmbed 抗锯齿插值 + Vision Encoder + 2x2 Replicate-Pad Unshuffle + DWConv + VisualCausalFlow + DepthFusion（支持动态 Batch）。"""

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
        b = pixel_values.size(0)
        hp, wp = grid[0], grid[1]
        wy, wx = _aa_bilinear_1d(self.pos_side, hp), _aa_bilinear_1d(self.pos_side, wp)
        pos = torch.matmul(wy.unsqueeze(0), torch.matmul(self.pos_grid, wx.t())).reshape(768, hp * wp).t().unsqueeze(0)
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
        tokens_3072 = g_even.reshape(b, ho, 2, wo, 2, 768).permute(0, 1, 3, 5, 2, 4).reshape(b, m_vis, 3072)

        h = self.proj.mlp(self.proj.norm(tokens_3072))
        h_2d = h.view(b, ho, wo, 512).permute(0, 3, 1, 2)
        h_pad = F.pad(h_2d, (1, 1, 1, 1), mode="replicate")
        dw_w = self.proj.dw_weight.t().contiguous().view(512, 1, 3, 3)
        h_dw = F.conv2d(h_pad, dw_w, bias=self.proj.dw_bias, groups=512).permute(0, 2, 3, 1).reshape(b, m_vis, 512)
        h = h + h_dw

        cf = self.proj.causal_flow
        h_cf = _rms(h, cf.norm.weight, cf.norm.eps)
        q, k, v = F.linear(h_cf, cf.wqkv.weight).view(b, m_vis, 3, 8, 64).permute(2, 0, 3, 1, 4).unbind(0)
        p = torch.arange(m_vis, device=h.device, dtype=torch.long)
        horiz = p[:, None] >= p[None, :]
        oy, ox = torch.div(p, wo, rounding_mode="floor"), p % wo
        v_rank = (wo - 1 - ox) * ho + oy
        vert = v_rank[:, None] >= v_rank[None, :]
        dual = torch.cat([horiz[None, None].expand(1, 4, m_vis, m_vis), vert[None, None].expand(1, 4, m_vis, m_vis)], dim=1)
        att_mask = torch.where(dual, torch.zeros((), dtype=h.dtype, device=h.device), torch.full((), float("-inf"), dtype=h.dtype, device=h.device))
        ctx = torch.matmul((torch.matmul(q, k.transpose(-1, -2)) / 8.0 + att_mask).softmax(-1), v).transpose(1, 2).reshape(b, m_vis, 512)
        vis_emb = _rms(h + F.linear(ctx, cf.wo.weight) * cf.flow_gate, self.proj.out_norm.weight, self.proj.out_norm.eps)

        normed_list = []
        for idx, s in enumerate(states_12):
            se, _, _ = _pad_to_even_spatial(s, hp, wp)
            pooled = se.reshape(b, ho, 2, wo, 2, 768).mean(dim=(2, 4)).reshape(b, m_vis, 768)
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
        t_len, presents = tokens.size(1), []
        for i, layer in enumerate(self.dec.layers):
            x = x + F.pad(depth_res[i], (0, 0, 0, t_len))
            b, s, _ = x.shape
            h = _rms(x, layer.attn_norm.weight, layer.attn_norm.eps)
            at = layer.attn
            q = _rms(at.w_q(h).view(b, s, 8, 64), at.q_norm.weight, at.q_norm.eps)
            k = _rms(at.w_k(h).view(b, s, 2, 64), at.k_norm.weight, at.k_norm.eps)
            v = at.w_v(h).view(b, s, 2, 64)
            q, k = _rope(q, cos, sin), _rope(k, cos, sin)
            k = torch.cat([past[2 * i], k.transpose(1, 2)], dim=2)
            v = torch.cat([past[2 * i + 1], v.transpose(1, 2)], dim=2)
            kr, vr = k.repeat_interleave(4, dim=1), v.repeat_interleave(4, dim=1)
            att = torch.matmul(q.transpose(1, 2), kr.transpose(-1, -2)) / 8.0 + mask
            ctx = torch.matmul(att.softmax(-1), vr).transpose(1, 2).reshape(b, s, 512)
            x = x + at.w_o(ctx) * layer.attn_res_scale
            hf = _rms(x, layer.ffn_norm.weight, layer.ffn_norm.eps)
            x = x + layer.ffn.w_down(F.silu(layer.ffn.w_gate(hf)) * layer.ffn.w_up(hf)) * layer.ffn_res_scale
            presents += [k, v]
        logits = self.dec.output_head(_rms(x[:, -1], self.dec.final_norm.weight, self.dec.final_norm.eps))
        return logits, torch.stack(presents)


def _vis_angles(ho: int, wo: int, inv: np.ndarray) -> np.ndarray:
    ys, xs = np.divmod(np.arange(ho * wo, dtype=np.float32), wo)
    return np.concatenate([ys[:, None] * inv, xs[:, None] * inv], axis=1)


def verify_parity(pt_model: nn.Module, out_dir: pathlib.Path) -> None:
    from PIL import Image, ImageDraw
    tok = Tokenizer.from_file(str(out_dir / "hayai-ocr-tokenizer.json"))
    v_sess = ort.InferenceSession(str(out_dir / "hayai-ocr-vision.onnx"), providers=["CPUExecutionProvider"])
    d_sess = ort.InferenceSession(str(out_dir / "hayai-ocr-decoder.onnx"), providers=["CPUExecutionProvider"])
    inv = np.array([1.0 / (10000.0 ** (2 * k / 32.0)) for k in range(16)], dtype=np.float32)
    bos_ang = np.concatenate([64.0 * inv, 64.0 * inv], axis=0)[None]

    # 1. 奇数网格 5x7 Prefill 与 Vision B=2 批维一致性
    hp, wp = 5, 7
    pix2 = np.random.RandomState(42).uniform(-1.0, 1.0, (2, hp * wp, 768)).astype(np.float32)
    ve_b2, dr_b2 = v_sess.run(None, {"grid": np.array([hp, wp], np.int64), "pixel_values": pix2})
    ve_0, dr_0 = v_sess.run(None, {"grid": np.array([hp, wp], np.int64), "pixel_values": pix2[:1]})
    ve_1, dr_1 = v_sess.run(None, {"grid": np.array([hp, wp], np.int64), "pixel_values": pix2[1:2]})
    v_diff = max(float(np.max(np.abs(ve_b2 - np.concatenate([ve_0, ve_1], axis=0)))),
                 float(np.max(np.abs(dr_b2 - np.concatenate([dr_0, dr_1], axis=1)))))
    assert v_diff < 1e-4, f"Vision B=2 与逐图不一致: {v_diff}"

    ho, wo = (hp + 1) // 2, (wp + 1) // 2
    mv = ho * wo
    ang = np.concatenate([_vis_angles(ho, wo, inv), bos_ang], axis=0)[None]
    mk = np.zeros((1, 1, mv + 1, mv + 1), dtype=np.float32)
    mk[:, :, :mv, mv:] = -np.inf
    logits, _ = d_sess.run(None, {
        "vision": ve_0, "depth_res": dr_0, "tokens": np.array([[16001]], np.int64),
        "cos": np.cos(ang), "sin": np.sin(ang), "mask": mk, "past": np.zeros((24, 1, 2, 0, 64), np.float32),
    })
    with torch.no_grad():
        res = pt_model(torch.from_numpy(pix2[:1]), torch.ones((1, hp * wp), dtype=torch.bool),
                       torch.tensor([[hp, wp]], dtype=torch.long), torch.tensor([[16001]], dtype=torch.long))
        pt_last = (res[0] if isinstance(res, tuple) else getattr(res, "logits", res))
        pt_last = pt_last[:, -1] if pt_last.ndim == 3 else pt_last
        diff = float(np.max(np.abs(logits - pt_last.cpu().numpy())))
        print(f"ORT_VS_PYTORCH_PREFILL_MAX_DIFF={diff:.6f}, vision_b2_diff={v_diff:.6f}, tok_vocab={tok.get_vocab_size()}")
        assert diff < 1e-3, f"Prefill logits 偏差过大: {diff}"

    # 2. 异尺寸 B=2 动态 Batch 贪婪解码（同时覆盖 B=1 与 B=2）
    ip = AutoImageProcessor.from_pretrained(REPO_ID, revision=HAYAI_REVISION, trust_remote_code=True)
    samples = []
    for size, txt in [((240, 80), "Hello 123!"), ((160, 120), "Test 456")]:
        im = Image.new("RGB", size, (255, 255, 255))
        ImageDraw.Draw(im).text((10, 22), txt, fill=(0, 0, 0))
        feat = ip(im, max_patches=384, return_tensors="pt")
        hr, wr = int(feat["spatial_shapes"][0, 0]), int(feat["spatial_shapes"][0, 1])
        pt_ids = pt_model._reference_generate(feat["pixel_values"].float(), feat["pixel_attention_mask"], feat["spatial_shapes"], 16001, 16002, 16000, 32, torch.device("cpu"))[0].tolist()
        ve, dr = v_sess.run(None, {"grid": np.array([hr, wr], np.int64), "pixel_values": feat["pixel_values"].float().numpy()[:, : hr * wr]})
        hor, wor = (hr + 1) // 2, (wr + 1) // 2
        samples.append(([i for i in pt_ids[1:] if i not in (16000, 16002)], ve, dr, hor, wor, hor * wor))

    m_max = max(s[5] for s in samples)
    b_cnt = len(samples)
    vis_b = np.zeros((b_cnt, m_max, 512), np.float32)
    dep_b = np.zeros((12, b_cnt, m_max, 512), np.float32)
    ang_b = np.zeros((b_cnt, m_max + 1, 32), np.float32)
    mk_b = np.full((b_cnt, 1, m_max + 1, m_max + 1), -np.inf, np.float32)
    for bi, (_, ve, dr, hor, wor, mvi) in enumerate(samples):
        vis_b[bi, :mvi], dep_b[:, bi, :mvi] = ve[0], dr[:, 0]
        ang_b[bi, :mvi], ang_b[bi, m_max] = _vis_angles(hor, wor, inv), bos_ang[0]
        mk_b[bi, 0, :mvi, :mvi] = 0.0
        for pr in range(mvi, m_max):
            mk_b[bi, 0, pr, pr] = 0.0
        mk_b[bi, 0, m_max, :mvi], mk_b[bi, 0, m_max, m_max] = 0.0, 0.0

    lg, past = d_sess.run(None, {
        "vision": vis_b, "depth_res": dep_b, "tokens": np.full((b_cnt, 1), 16001, np.int64),
        "cos": np.cos(ang_b), "sin": np.sin(ang_b), "mask": mk_b, "past": np.zeros((24, b_cnt, 2, 0, 64), np.float32),
    })
    ort_gens, finished = [[], []], [False, False]
    nxt = [int(np.argmax(lg[bi])) for bi in range(b_cnt)]
    for step in range(1, 33):
        for bi in range(b_cnt):
            if not finished[bi]:
                if nxt[bi] in (16000, 16002): finished[bi] = True
                else: ort_gens[bi].append(nxt[bi])
        if all(finished) or step == 32: break
        t_ang = np.repeat(np.concatenate([(64.0 + step) * inv, (64.0 + step) * inv])[None, None], b_cnt, axis=0)
        mk_s = np.zeros((b_cnt, 1, 1, past.shape[3] + 1), np.float32)
        for bi, (_, _, _, _, _, mvi) in enumerate(samples):
            if mvi < m_max: mk_s[bi, 0, 0, mvi:m_max] = -np.inf
        lg, past = d_sess.run(None, {
            "vision": np.zeros((b_cnt, 0, 512), np.float32), "depth_res": np.zeros((12, b_cnt, 0, 512), np.float32),
            "tokens": np.array([[16000 if finished[bi] else nxt[bi]] for bi in range(b_cnt)], np.int64),
            "cos": np.cos(t_ang), "sin": np.sin(t_ang), "mask": mk_s, "past": past,
        })
        nxt = [int(np.argmax(lg[bi])) for bi in range(b_cnt)]

    for bi, (pt_gen, _, _, _, _, mvi) in enumerate(samples):
        print(f"BATCH_DECODE_PARITY[{bi}] (m_vis={mvi}/{m_max}) pt={tok.decode(pt_gen)!r} ort={tok.decode(ort_gens[bi])!r}")
        assert pt_gen == ort_gens[bi], f"B=2 样本 {bi} token 不一致: {pt_gen} vs {ort_gens[bi]}"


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
    model = AutoModel.from_pretrained(REPO_ID, revision=HAYAI_REVISION, trust_remote_code=True).eval().float().requires_grad_(False)
    if verify_only: return verify_parity(model, out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(hf_hub_download(REPO_ID, "tokenizer.json", revision=HAYAI_REVISION), out_dir / "hayai-ocr-tokenizer.json")
    with torch.no_grad():
        hp, wp, b_exp = 5, 7, 2
        torch.onnx.export(
            VisionCore(model), (torch.randn(b_exp, hp * wp, 768), torch.tensor([hp, wp], dtype=torch.long)),
            str(out_dir / "hayai-ocr-vision.onnx"), input_names=["pixel_values", "grid"], output_names=["vis_emb", "depth_res"],
            dynamic_axes={"pixel_values": {0: "B", 1: "N"}, "vis_emb": {0: "B", 1: "M"}, "depth_res": {1: "B", 2: "M"}},
            opset_version=18, dynamo=False,
        )
        m, t, l_len = 12, 1, 3
        torch.onnx.export(
            DecoderV27(model.decoder),
            (torch.randn(b_exp, m, 512), torch.randn(12, b_exp, m, 512), torch.full((b_exp, t), 16001, dtype=torch.long),
             torch.randn(b_exp, m + t, 32), torch.randn(b_exp, m + t, 32),
             torch.zeros(b_exp, 1, m + t, l_len + m + t), torch.randn(24, b_exp, 2, l_len, 64)),
            str(out_dir / "hayai-ocr-decoder.onnx"),
            input_names=["vision", "depth_res", "tokens", "cos", "sin", "mask", "past"], output_names=["logits", "present"],
            dynamic_axes={"vision": {0: "B", 1: "M"}, "depth_res": {1: "B", 2: "M"}, "tokens": {0: "B", 1: "T"},
                          "cos": {0: "B", 1: "S"}, "sin": {0: "B", 1: "S"}, "mask": {0: "B", 2: "S", 3: "LS"},
                          "past": {1: "B", 3: "L"}, "logits": {0: "B"}, "present": {1: "B", 3: "LS"}},
            opset_version=18, dynamo=False,
        )
    verify_parity(model, out_dir)
    manifest = {
        "id": "hayai-v2.7-onnx", "name": "Hayai OCR v2.7 Supernova (ONNX)", "task": "ocr", "backend": "ort",
        "arch": "hayai_v2_7", "languages": ["ja", "ko", "zh", "en"],
        "files": [{"role": r, "path": fn, "sha256": sha256_file(out_dir / fn)} for r, fn in [
            ("vision", "hayai-ocr-vision.onnx"), ("decoder", "hayai-ocr-decoder.onnx"), ("tokenizer", "hayai-ocr-tokenizer.json")]],
        "input": {"max_patches": 384, "min_patches": 64},
        "defaults": {"max_new_tokens": 256, "text_rope_offset": 64.0, "max_batch_size": 8},
    }
    (out_dir / "model.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    print("EXPORT_HAYAI_V27_DONE")


if __name__ == "__main__":
    main()
