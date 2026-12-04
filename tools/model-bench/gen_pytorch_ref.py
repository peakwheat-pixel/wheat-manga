"""使用 PyTorch 原版参考实现生成黄金对拍数据（ref_regions.json / ref_clean.png / timing.json）。"""

import argparse
import json
import pathlib
import time
import warnings

import numpy as np
import onnxruntime as ort
import torch
import torch.nn as nn
import torch.nn.functional as F
from PIL import Image
from safetensors.torch import load_file
from tokenizers import Tokenizer
from transformers import AutoImageProcessor, AutoModel

warnings.filterwarnings("ignore")

DEFAULT_MODELS = pathlib.Path(r"C:\Users\49745\AppData\Roaming\NewMangaV2\models")
HAYAI_REPO = "JustANormalTinkerer/hayai-ocr-v2.7-supernova"


class PyFourierUnit(nn.Module):
    def __init__(self, in_c: int, out_c: int):
        super().__init__()
        self.conv_layer = nn.Conv2d(in_c * 2, out_c * 2, 1, bias=False)
        self.bn = nn.BatchNorm2d(out_c * 2)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        b, c, h, w = x.shape
        ff = torch.fft.rfft2(x.float(), norm="ortho")
        cat = torch.stack([ff.real, ff.imag], dim=2).reshape(b, c * 2, h, w // 2 + 1)
        y = F.relu(self.bn(self.conv_layer(cat)))
        re, im = y[:, 0::2], y[:, 1::2]
        return torch.fft.irfft2(torch.complex(re.float(), im.float()), s=(h, w), norm="ortho")


class PySpectralTransform(nn.Module):
    def __init__(self, in_c: int, out_c: int):
        super().__init__()
        mid = out_c // 2
        self.conv1 = nn.Sequential(nn.Conv2d(in_c, mid, 1, bias=False), nn.BatchNorm2d(mid), nn.ReLU())
        self.fu = PyFourierUnit(mid, mid)
        self.conv2 = nn.Conv2d(mid, out_c, 1, bias=False)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        x1 = self.conv1(x)
        return self.conv2(x1 + self.fu(x1))


class PyFFC(nn.Module):
    def __init__(self, in_c: int, out_c: int, k: int, stride: int, pad: int, r_in: float, r_out: float):
        super().__init__()
        in_cg, out_cg = round(in_c * r_in), round(out_c * r_out)
        in_cl, out_cl = in_c - in_cg, out_c - out_cg
        kw = dict(kernel_size=k, stride=stride, padding=pad, padding_mode="reflect", bias=False)
        if in_cl > 0 and out_cl > 0:
            self.convl2l = nn.Conv2d(in_cl, out_cl, **kw)
        if in_cl > 0 and out_cg > 0:
            self.convl2g = nn.Conv2d(in_cl, out_cg, **kw)
        if in_cg > 0 and out_cl > 0:
            self.convg2l = nn.Conv2d(in_cg, out_cl, **kw)
        if in_cg > 0 and out_cg > 0:
            self.convg2g = PySpectralTransform(in_cg, out_cg)


class PyFfcBnAct(nn.Module):
    def __init__(self, in_c: int, out_c: int, k: int, stride: int, pad: int, r_in: float, r_out: float):
        super().__init__()
        out_cg = round(out_c * r_out)
        out_cl = out_c - out_cg
        self.ffc = PyFFC(in_c, out_c, k, stride, pad, r_in, r_out)
        if out_cl > 0:
            self.bn_l = nn.BatchNorm2d(out_cl)
        if out_cg > 0:
            self.bn_g = nn.BatchNorm2d(out_cg)

    def forward(self, xl, xg):
        ol = self.ffc.convl2l(xl) if hasattr(self.ffc, "convl2l") and xl is not None else None
        if hasattr(self.ffc, "convg2l") and xg is not None:
            add = self.ffc.convg2l(xg)
            ol = add if ol is None else ol + add
        og = self.ffc.convl2g(xl) if hasattr(self.ffc, "convl2g") and xl is not None else None
        if hasattr(self.ffc, "convg2g") and xg is not None:
            add = self.ffc.convg2g(xg)
            og = add if og is None else og + add
        if ol is not None:
            ol = F.relu(self.bn_l(ol))
        if og is not None:
            og = F.relu(self.bn_g(og))
        return ol, og


class PyResnetBlock(nn.Module):
    def __init__(self, dim: int):
        super().__init__()
        self.conv1 = PyFfcBnAct(dim, dim, 3, 1, 1, 0.75, 0.75)
        self.conv2 = PyFfcBnAct(dim, dim, 3, 1, 1, 0.75, 0.75)

    def forward(self, xl, xg):
        hl, hg = self.conv1(xl, xg)
        ol, og = self.conv2(hl, hg)
        return xl + ol, xg + og


class PyBigLama(nn.Module):
    def __init__(self, weights_path: pathlib.Path, device: torch.device):
        super().__init__()
        m = nn.ModuleDict()
        m["1"] = PyFfcBnAct(4, 64, 7, 1, 3, 0.0, 0.0)
        m["2"] = PyFfcBnAct(64, 128, 3, 2, 1, 0.0, 0.0)
        m["3"] = PyFfcBnAct(128, 256, 3, 2, 1, 0.0, 0.0)
        m["4"] = PyFfcBnAct(256, 512, 3, 2, 1, 0.0, 0.75)
        for i in range(5, 23):
            m[str(i)] = PyResnetBlock(512)
        m["24"] = nn.ConvTranspose2d(512, 256, 3, stride=2, padding=1, output_padding=1)
        m["25"] = nn.BatchNorm2d(256)
        m["27"] = nn.ConvTranspose2d(256, 128, 3, stride=2, padding=1, output_padding=1)
        m["28"] = nn.BatchNorm2d(128)
        m["30"] = nn.ConvTranspose2d(128, 64, 3, stride=2, padding=1, output_padding=1)
        m["31"] = nn.BatchNorm2d(64)
        m["34"] = nn.Conv2d(64, 3, 7, padding=3, padding_mode="reflect")
        self.model = m
        sd = {k: v for k, v in load_file(str(weights_path)).items() if not k.endswith("num_batches_tracked")}
        self.load_state_dict(sd, strict=True)
        self.eval().to(device)
        self.device = device

    @torch.no_grad()
    def inpaint(self, rgb_img: Image.Image, mask_img: Image.Image) -> Image.Image:
        w, h = rgb_img.size
        pw, ph = (w + 7) & ~7, (h + 7) & ~7
        arr = np.asarray(rgb_img, dtype=np.float32) / 255.0
        m_arr = (np.asarray(mask_img.convert("L"), dtype=np.uint8) > 127).astype(np.float32)
        pad_img = np.pad(arr, ((0, ph - h), (0, pw - w), (0, 0)), mode="edge")
        pad_m = np.pad(m_arr, ((0, ph - h), (0, pw - w)), mode="edge")
        kept = pad_img * (1.0 - pad_m[:, :, None])
        x = np.concatenate([kept.transpose(2, 0, 1), pad_m[None]], axis=0)[None]
        t = torch.from_numpy(x).to(self.device)
        xl, xg = self.model["1"](t, None)
        for i in ("2", "3", "4"):
            xl, xg = self.model[i](xl, xg)
        for i in range(5, 23):
            xl, xg = self.model[str(i)](xl, xg)
        cat = torch.cat([xl, xg], dim=1)
        for c_i, b_i in (("24", "25"), ("27", "28"), ("30", "31")):
            cat = F.relu(self.model[b_i](self.model[c_i](cat)))
        pred = torch.sigmoid(self.model["34"](cat))[0, :, :h, :w].permute(1, 2, 0).cpu().numpy()
        out = arr.copy()
        sel = m_arr > 0.5
        out[sel] = pred[sel]
        del t, xl, xg, cat, pred
        if self.device.type == "cuda":
            torch.cuda.empty_cache()
        return Image.fromarray(np.clip(np.round(out * 255.0), 0, 255).astype(np.uint8))


def _box_iou_xywh(a, b) -> float:
    ix1, iy1 = max(a[0], b[0]), max(a[1], b[1])
    ix2, iy2 = min(a[0] + a[2], b[0] + b[2]), min(a[1] + a[3], b[1] + b[3])
    inter = max(0.0, ix2 - ix1) * max(0.0, iy2 - iy1)
    u = a[2] * a[3] + b[2] * b[3] - inter
    return inter / u if u > 1e-9 else 0.0


def _rfdetr_infer_tile(sess, tile: Image.Image, thresholds=(0.35, 0.20, 0.50, 0.50)):
    t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
    arr = F.interpolate(t_in, size=(1152, 1152), mode="bilinear", align_corners=False, antialias=True)[0].permute(1, 2, 0).numpy()
    mean = np.array([0.485, 0.456, 0.406], np.float32)
    std = np.array([0.229, 0.224, 0.225], np.float32)
    inp = ((arr - mean) / std).transpose(2, 0, 1)[None]
    dets, labels, _ = sess.run(None, {"input": inp})
    probs = 1.0 / (1.0 + np.exp(-labels[0, :, :4]))
    out = []
    for q in range(dets.shape[1]):
        best_cls, best_sc = None, 0.0
        for c in range(4):
            sc = float(probs[q, c])
            if sc >= thresholds[c] and sc > best_sc:
                best_sc, best_cls = sc, c
        if best_cls not in (0, 1):
            continue
        cx, cy, bw, bh = dets[0, q]
        x = max(0.0, float(cx - bw * 0.5))
        y = max(0.0, float(cy - bh * 0.5))
        out.append((best_cls, best_sc, [x, y, min(1.0 - x, float(bw)), min(1.0 - y, float(bh))]))
    return out


def detect_rfdetr_ref(sess, img: Image.Image):
    w, h = img.size
    cands = []
    is_long = h / max(1, w) > 4.0
    if is_long:
        tile_h = max(256, min(1152, h))
        step = max(1, tile_h - 128)
        y0 = 0
        while y0 < h:
            y1 = min(h, y0 + tile_h)
            for cls, sc, bx in _rfdetr_infer_tile(sess, img.crop((0, y0, w, y1))):
                sh = y1 - y0
                cands.append((cls, sc, [bx[0], (y0 + bx[1] * sh) / h, bx[2], bx[3] * sh / h]))
            if y1 >= h:
                break
            y0 += step
    else:
        cands = _rfdetr_infer_tile(sess, img)
    nms_thr = 0.45 if is_long else 0.55
    cands.sort(key=lambda t: t[1], reverse=True)
    kept = []
    for item in cands:
        if all(item[0] != k[0] or _box_iou_xywh(item[2], k[2]) < nms_thr for k in kept):
            kept.append(item)
    return kept


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--in-dir", default="tools/model-bench/golden_raw")
    p.add_argument("--rust-dir", default="tools/model-bench/rust_out")
    p.add_argument("--out-dir", default="tools/model-bench/golden")
    args = p.parse_args()

    in_dir, rust_dir, out_dir = pathlib.Path(args.in_dir), pathlib.Path(args.rust_dir), pathlib.Path(args.out_dir)
    dev = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    det_path = str(DEFAULT_MODELS / "detector/rfdetr-seg-2xl/rfdetr-seg-2xlarge.onnx")
    det_sess = ort.InferenceSession(det_path, providers=["CPUExecutionProvider"])
    ocr_model = AutoModel.from_pretrained(HAYAI_REPO, trust_remote_code=True).eval().float().to(dev)
    ocr_proc = AutoImageProcessor.from_pretrained(HAYAI_REPO, trust_remote_code=True)
    tok = Tokenizer.from_file(str(DEFAULT_MODELS / "ocr/hayai-v2.7-onnx/hayai-ocr-tokenizer.json"))
    lama = PyBigLama(DEFAULT_MODELS / "inpaint/lama-manga/lama-manga.safetensors", dev)

    files = sorted(f for f in in_dir.iterdir() if f.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp"))
    for img_path in files:
        stem = img_path.stem
        case_out = out_dir / stem
        case_out.mkdir(parents=True, exist_ok=True)
        img = Image.open(img_path).convert("RGB")
        w, h = img.size

        t0 = time.perf_counter()
        dets = detect_rfdetr_ref(det_sess, img)
        det_ms = int((time.perf_counter() - t0) * 1000)

        t1 = time.perf_counter()
        ref_rows = []
        for idx, (cls, sc, bbox) in enumerate(dets):
            x0 = max(0, int(np.floor(bbox[0] * w)) - 6)
            y0 = max(0, int(np.floor(bbox[1] * h)) - 6)
            x1 = min(w, int(np.ceil((bbox[0] + bbox[2]) * w)) + 6)
            y1 = min(h, int(np.ceil((bbox[1] + bbox[3]) * h)) + 6)
            crop = img.crop((x0, y0, max(x0 + 1, x1), max(y0 + 1, y1)))
            feat = ocr_proc(crop, max_patches=384, return_tensors="pt")
            ids = ocr_model._reference_generate(
                feat["pixel_values"].float().to(dev),
                feat["pixel_attention_mask"].to(dev),
                feat["spatial_shapes"].to(dev),
                16001, 16002, 16000, 256, dev,
            )[0].tolist()
            txt = tok.decode([i for i in ids[1:] if i not in (16000, 16002)], skip_special_tokens=True).strip()
            ref_rows.append({"index": idx, "bbox": bbox, "confidence": sc, "source_text": txt})
        ocr_ms = int((time.perf_counter() - t1) * 1000)
        (case_out / "ref_regions.json").write_text(json.dumps(ref_rows, ensure_ascii=False, indent=2), encoding="utf-8")

        t2 = time.perf_counter()
        mask_p = rust_dir / stem / "mask.png"
        if mask_p.is_file():
            lama.inpaint(img, Image.open(mask_p)).save(case_out / "ref_clean.png")
        lama_ms = int((time.perf_counter() - t2) * 1000)
        (case_out / "timing.json").write_text(
            json.dumps({"det_ms": det_ms, "ocr_ms": ocr_ms, "lama_ms": lama_ms, "total_ms": det_ms + ocr_ms + lama_ms}, indent=2),
            encoding="utf-8",
        )
        print(f"[ref:{stem}] boxes={len(ref_rows)} det={det_ms}ms ocr={ocr_ms}ms lama={lama_ms}ms")


if __name__ == "__main__":
    main()
