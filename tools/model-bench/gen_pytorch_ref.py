"""使用 PyTorch 原版参考实现生成黄金对拍数据（ref_regions.json / ref_clean.png / timing.json）。"""

import argparse
import hashlib
import json
import os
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
from transformers import AutoImageProcessor, AutoModel, AutoModelForObjectDetection
from bench import box_iou
from detector_preprocess import detector_preprocess, export_preprocess_tensor
warnings.filterwarnings("ignore")

_APPDATA = pathlib.Path(os.environ.get("APPDATA") or (pathlib.Path.home() / "AppData/Roaming"))
DEFAULT_MODELS = pathlib.Path(os.environ.get("NEW_MANGA_MODELS_DIR") or (_APPDATA / "NewMangaV2/models"))
HAYAI_REPO = "JustANormalTinkerer/hayai-ocr-v2.7-supernova"
HAYAI_REVISION = os.environ.get("HAYAI_REVISION", "90fc61482c33858ee9ea227cd797f6fdff33345c")
RTDETR_REPO = "ogkalu/comic-text-and-bubble-detector"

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

def _tiled_detect(img: Image.Image, tile_size: int, infer_tile_fn):
    w, h = img.size
    cands = []
    is_long = h / max(1, w) > 4.0
    if is_long:
        th = max(256, min(tile_size, h))
        step = max(1, th - 128)
        y0 = 0
        while y0 < h:
            sy = (h - th) if (y0 + th >= h and h > th) else y0
            y1 = min(h, sy + th)
            for cls, sc, bx in infer_tile_fn(img.crop((0, sy, w, y1))):
                sh = y1 - sy
                cands.append((cls, sc, [bx[0], (sy + bx[1] * sh) / h, bx[2], bx[3] * sh / h]))
            if y1 >= h:
                break
            y0 += step
    else:
        cands = infer_tile_fn(img)
    nms_thr = 0.45 if is_long else 0.55
    cands.sort(key=lambda t: t[1], reverse=True)
    kept = []
    def _overlap(a, b):
        inter = max(0.0, min(a[0] + a[2], b[0] + b[2]) - max(a[0], b[0])) * max(0.0, min(a[1] + a[3], b[1] + b[3]) - max(a[1], b[1]))
        ma = min(max(0.0, a[2] * a[3]), max(0.0, b[2] * b[3]))
        return box_iou(a, b) >= nms_thr or (ma > 1e-9 and inter / ma >= 0.80)
    for item in cands:
        if all(item[0] != k[0] or not _overlap(item[2], k[2]) for k in kept):
            kept.append(item)
    return kept

def _rfdetr_tile(sess, tile: Image.Image):
    dets, labels, _ = sess.run(None, {"input": detector_preprocess(tile)})
    probs = 1.0 / (1.0 + np.exp(-labels[0, :, :4]))
    thresholds = (0.35, 0.20, 0.50, 0.50)
    out = []
    for q in range(dets.shape[1]):
        best_cls, best_sc = None, 0.0
        for c in range(4):
            sc = float(probs[q, c])
            if sc >= thresholds[c] and sc > best_sc:
                best_sc, best_cls = sc, c
        if best_cls in (0, 1):
            cx, cy, bw, bh = dets[0, q]
            x, y = max(0.0, float(cx - bw * 0.5)), max(0.0, float(cy - bh * 0.5))
            x1, y1 = min(1.0, float(cx + bw * 0.5)), min(1.0, float(cy + bh * 0.5))
            if x1 > x and y1 > y:
                out.append((best_cls, best_sc, [x, y, x1 - x, y1 - y]))
    return out

def _rtdetr_tile_pt(pt_model, proc, dev, tile: Image.Image, conf: float = 0.35):
    w, h = tile.size
    t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
    # antialias=True 与官方预处理 resample=2（PIL BILINEAR）更接近，实测 15/16；False 退化到 6/16。
    # 已知差异 kr_strip_02 21 vs 19：官方后处理把 (query × class) 展平后 topk，同一 query 可同时出
    # text_bubble 与 text_free；Rust 每 query 只取 argmax（对产品更合理，同一条文字不该重复）。
    pix = F.interpolate(t_in, size=(640, 640), mode="bilinear", align_corners=False, antialias=True).to(dev)
    with torch.no_grad():
        res = proc.post_process_object_detection(pt_model(pixel_values=pix), target_sizes=torch.tensor([(h, w)], device=dev), threshold=conf)[0]
    out = []
    for lbl, sc, bx in zip(res["labels"].tolist(), res["scores"].tolist(), res["boxes"].tolist()):
        if lbl in (1, 2):
            x1, y1, x2, y2 = max(0.0, bx[0] / w), max(0.0, bx[1] / h), min(1.0, bx[2] / w), min(1.0, bx[3] / h)
            out.append((int(lbl), float(sc), [x1, y1, max(0.0, x2 - x1), max(0.0, y2 - y1)]))
    return out
def _enforce_strict_fp32(dev: torch.device) -> None:
    """与 Rust 端 ORT `.with_tf32(false)` 对齐，禁用 CUDA TF32 防止导入库重写标量精度。"""
    if dev.type == "cuda":
        torch.backends.cuda.matmul.allow_tf32 = False
        torch.backends.cudnn.allow_tf32 = False
def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--in-dir", default="tools/model-bench/golden_raw")
    p.add_argument("--rust-dir", default="tools/model-bench/rust_out")
    p.add_argument("--out-dir", default="tools/model-bench/golden")
    p.add_argument("--detector", choices=("rfdetr-seg-2xl", "rtdetr-v2"), default="rfdetr-seg-2xl")
    p.add_argument("--rfdetr-pt-loader", help="可选 module:fn，返回独立 PyTorch RF-DETR 检测函数 (img)->dets")
    p.add_argument("--allow-cross-check-ref", action="store_true", help="未提供 PyTorch 检测加载器时退回 ONNX Runtime 自比对（仅调试，不是独立参考）")
    p.add_argument("--detect-only", action="store_true")
    args = p.parse_args()
    in_dir, rust_dir, out_dir = pathlib.Path(args.in_dir), pathlib.Path(args.rust_dir), pathlib.Path(args.out_dir)
    dev = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    if args.detector == "rtdetr-v2":
        rt_m = AutoModelForObjectDetection.from_pretrained(RTDETR_REPO).eval().to(dev)
        rt_proc = AutoImageProcessor.from_pretrained(RTDETR_REPO)
        det_backend, detect_fn = "pytorch", (lambda im: _tiled_detect(im, 640, lambda tile: _rtdetr_tile_pt(rt_m, rt_proc, dev, tile)))
    elif args.rfdetr_pt_loader:
        import importlib
        mod_name, fn_name = args.rfdetr_pt_loader.split(":", 1)
        det_backend, detect_fn = "pytorch", getattr(importlib.import_module(mod_name), fn_name)(dev)
    elif args.allow_cross_check_ref:
        det_sess = ort.InferenceSession(str(DEFAULT_MODELS / "detector/rfdetr-seg-2xl/rfdetr-seg-2xlarge.onnx"), providers=["CPUExecutionProvider"])
        det_backend, detect_fn = "onnx_cpu_cross_check", (lambda im: _tiled_detect(im, 1152, lambda tile: _rfdetr_tile(det_sess, tile)))
    else:
        p.error("rfdetr-seg-2xl 需要独立的 PyTorch 参考实现：请用 --rfdetr-pt-loader module:fn 提供；"
                "--allow-cross-check-ref 仅退回 ONNX Runtime 自比对，不能作为验收依据")
    _enforce_strict_fp32(dev)
    if not args.detect_only:
        ocr_model = AutoModel.from_pretrained(HAYAI_REPO, revision=HAYAI_REVISION, trust_remote_code=True).eval().float().to(dev)
        ocr_proc = AutoImageProcessor.from_pretrained(HAYAI_REPO, revision=HAYAI_REVISION, trust_remote_code=True)
        tok = Tokenizer.from_file(str(DEFAULT_MODELS / "ocr/hayai-v2.7-onnx/hayai-ocr-tokenizer.json"))
        lama = PyBigLama(DEFAULT_MODELS / "inpaint/lama-manga/lama-manga.safetensors", dev)
    _enforce_strict_fp32(dev)
    for img_path in sorted(f for f in in_dir.iterdir() if f.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp")):
        stem = img_path.stem
        case_out = out_dir / stem
        case_out.mkdir(parents=True, exist_ok=True)
        (case_out / "timing.json").write_text('{"complete": false}', encoding="utf-8")
        img = Image.open(img_path).convert("RGB")
        w, h = img.size
        # 送进检测模型的输入张量另存一份，供 bench.py 与 Rust 侧导出的逐元素比较（长图页不导出）
        export_preprocess_tensor(img, case_out, detector=args.detector)
        _enforce_strict_fp32(dev)
        t0 = time.perf_counter()
        dets = detect_fn(img)
        det_ms = int((time.perf_counter() - t0) * 1000)

        t1 = time.perf_counter()
        ref_rows = []
        for idx, (cls, sc, bbox) in enumerate(dets):
            txt = ""
            if not args.detect_only:
                x0, y0 = max(0, int(np.floor(bbox[0] * w)) - 6), max(0, int(np.floor(bbox[1] * h)) - 6)
                x1, y1 = min(w, int(np.ceil((bbox[0] + bbox[2]) * w)) + 6), min(h, int(np.ceil((bbox[1] + bbox[3]) * h)) + 6)
                feat = ocr_proc(img.crop((x0, y0, max(x0 + 1, x1), max(y0 + 1, y1))), max_patches=384, return_tensors="pt")
                ids = ocr_model._reference_generate(feat["pixel_values"].float().to(dev), feat["pixel_attention_mask"].to(dev), feat["spatial_shapes"].to(dev), 16001, 16002, 16000, 256, dev)[0].tolist()
                txt = tok.decode([i for i in ids[1:] if i not in (16000, 16002)], skip_special_tokens=True).strip()
            ref_rows.append({"index": idx, "bbox": bbox, "confidence": sc, "source_text": txt})
        ocr_ms = int((time.perf_counter() - t1) * 1000)
        (case_out / "ref_regions.json").write_text(json.dumps(ref_rows, ensure_ascii=False, indent=2), encoding="utf-8")

        lama_ms, mask_sha = 0, None
        if not args.detect_only and (rust_dir / stem / "mask.png").is_file():
            mask_sha = hashlib.sha256((rust_dir / stem / "mask.png").read_bytes()).hexdigest()
            t2 = time.perf_counter()
            lama.inpaint(img, Image.open(rust_dir / stem / "mask.png")).save(case_out / "ref_clean.png")
            lama_ms = int((time.perf_counter() - t2) * 1000)
        (case_out / "timing.json").write_text(json.dumps({"complete": mask_sha is not None, "mask_sha256": mask_sha, "source_sha256": hashlib.sha256(img_path.read_bytes()).hexdigest(), "detector_reference_backend": det_backend, "det_ms": det_ms, "ocr_ms": ocr_ms, "lama_ms": lama_ms, "total_ms": det_ms + ocr_ms + lama_ms}, indent=2), encoding="utf-8")
        print(f"[ref:{stem}] boxes={len(ref_rows)} det={det_ms}ms ocr={ocr_ms}ms lama={lama_ms}ms")

if __name__ == "__main__":
    main()
