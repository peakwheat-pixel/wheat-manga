"""开发期模型对拍量化评估脚本：对比 PyTorch 参考输出与 Rust 推理结果并执行强阈值验收。"""

import argparse
import json
import math
import pathlib
from typing import Any

from PIL import Image


def box_iou(a: list[float], b: list[float]) -> float:
    ax1, ay1, aw, ah = a
    bx1, by1, bw, bh = b
    ix1, iy1 = max(ax1, bx1), max(ay1, by1)
    ix2, iy2 = min(ax1 + aw, bx1 + bw), min(ay1 + ah, by1 + bh)
    inter = max(0.0, ix2 - ix1) * max(0.0, iy2 - iy1)
    union = max(0.0, aw * ah) + max(0.0, bw * bh) - inter
    return inter / union if union > 1e-9 else 0.0


def levenshtein(a: str, b: str) -> int:
    dp = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        prev = dp[0]
        dp[0] = i
        for j, cb in enumerate(b, 1):
            cur = dp[j]
            dp[j] = prev if ca == cb else 1 + min(prev, dp[j], dp[j - 1])
            prev = cur
    return dp[-1]


def _luma_grid(img: Image.Image) -> tuple[int, int, list[float]]:
    rgb = img.convert("RGB")
    w, h = rgb.size
    px = [0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2] for p in rgb.getdata()]
    return w, h, px


def _window_ssim(la: list[float], lb: list[float], w: int, h: int, win: int = 11, stride: int = 4) -> float:
    c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
    if w < win or h < win:
        win = min(w, h)
        stride = 1
    if win <= 0:
        return 1.0
    scores = []
    for y0 in range(0, h - win + 1, stride):
        for x0 in range(0, w - win + 1, stride):
            va_s, vb_s = [], []
            for dy in range(win):
                row = (y0 + dy) * w + x0
                va_s.extend(la[row : row + win])
                vb_s.extend(lb[row : row + win])
            n = len(va_s)
            ma, mb = sum(va_s) / n, sum(vb_s) / n
            va = sum((x - ma) ** 2 for x in va_s) / n
            vb = sum((y - mb) ** 2 for y in vb_s) / n
            cov = sum((x - ma) * (y - mb) for x, y in zip(va_s, vb_s)) / n
            scores.append(((2 * ma * mb + c1) * (2 * cov + c2)) / ((ma ** 2 + mb ** 2 + c1) * (va + vb + c2)))
    return sum(scores) / max(len(scores), 1)


def psnr_and_ssim(img_a: Image.Image, img_b: Image.Image) -> tuple[float, float]:
    w, h, la = _luma_grid(img_a)
    wb, hb, lb = _luma_grid(img_b)
    if (w, h) != (wb, hb):
        img_b = img_b.resize((w, h), Image.Resampling.BILINEAR)
        _, _, lb = _luma_grid(img_b)
    a = list(img_a.convert("RGB").getdata())
    b = list(img_b.convert("RGB").getdata())
    mse = sum((pa[c] - pb[c]) ** 2 for pa, pb in zip(a, b) for c in range(3)) / max(len(a) * 3, 1)
    psnr = 99.0 if mse < 1e-9 else 10.0 * math.log10((255.0 ** 2) / mse)
    return psnr, _window_ssim(la, lb, w, h)


def save_edge_compare(ref_img: Image.Image, rust_img: Image.Image, bbox: list[float], out_path: pathlib.Path) -> None:
    w, h = ref_img.size
    x0, y0 = max(0, int(bbox[0] * w) - 16), max(0, int(bbox[1] * h) - 16)
    x1, y1 = min(w, int((bbox[0] + bbox[2]) * w) + 16), min(h, int((bbox[1] + bbox[3]) * h) + 16)
    c1 = ref_img.crop((x0, y0, x1, y1)).resize(((x1 - x0) * 4, (y1 - y0) * 4), Image.Resampling.NEAREST)
    c2 = rust_img.crop((x0, y0, x1, y1)).resize(((x1 - x0) * 4, (y1 - y0) * 4), Image.Resampling.NEAREST)
    canvas = Image.new("RGB", (c1.width * 2 + 8, c1.height), (240, 240, 240))
    canvas.paste(c1, (0, 0))
    canvas.paste(c2, (c1.width + 8, 0))
    canvas.save(out_path)


def _load_timing(case_dir: pathlib.Path) -> dict[str, Any]:
    tp = case_dir / "timing.json"
    return json.loads(tp.read_text(encoding="utf-8")) if tp.is_file() else {}


def evaluate_case(ref_case: pathlib.Path, rust_case: pathlib.Path, out_dir: pathlib.Path) -> dict[str, Any]:
    ref_reg = json.loads((ref_case / "ref_regions.json").read_text(encoding="utf-8"))
    rust_reg = json.loads((rust_case / "regions.json").read_text(encoding="utf-8"))
    ious, cers = [], []
    for rr in ref_reg:
        best_iou, best_txt = 0.0, ""
        for ru in rust_reg:
            v = box_iou(rr["bbox"], ru["bbox"])
            if v > best_iou:
                best_iou, best_txt = v, ru.get("source_text", "")
        ious.append(best_iou)
        gt = rr.get("source_text", "")
        if gt:
            cers.append(levenshtein(gt, best_txt) / max(len(gt), 1))

    ref_n, rust_n = len(ref_reg), len(rust_reg)
    count_match_rate = 1.0 if (ref_n == 0 and rust_n == 0) else max(0.0, 1.0 - abs(ref_n - rust_n) / max(ref_n, rust_n, 1))
    psnr, ssim = 0.0, 0.0
    if (ref_case / "ref_clean.png").is_file() and (rust_case / "clean.png").is_file():
        img_ref, img_rust = Image.open(ref_case / "ref_clean.png"), Image.open(rust_case / "clean.png")
        psnr, ssim = psnr_and_ssim(img_ref, img_rust)
        if ref_reg:
            save_edge_compare(img_ref, img_rust, ref_reg[0]["bbox"], out_dir / f"edge_compare_{ref_case.name}.png")

    mean_iou = sum(ious) / max(len(ious), 1) if ious else 1.0
    mean_cer = sum(cers) / max(len(cers), 1) if cers else 0.0
    t_rust = _load_timing(rust_case)
    t_ref = _load_timing(ref_case)
    passed = count_match_rate >= 0.98 and mean_iou >= 0.95 and mean_cer <= 0.005 and (
        not (ref_case / "ref_clean.png").is_file() or (psnr >= 35.0 and ssim >= 0.97)
    )
    return {
        "case": ref_case.name,
        "ref_count": ref_n,
        "rust_count": rust_n,
        "count_match_rate": round(count_match_rate, 4),
        "mean_iou": round(mean_iou, 4),
        "cer_diff": round(mean_cer, 4),
        "psnr": round(psnr, 2),
        "ssim": round(ssim, 4),
        "rust_ms": t_rust.get("total_ms"),
        "ref_ms": t_ref.get("total_ms"),
        "passed": passed,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="New Manga v2 模型对拍评估")
    parser.add_argument("--ref-dir", required=True)
    parser.add_argument("--rust-dir", required=True)
    parser.add_argument("--out-dir", required=True)
    args = parser.parse_args()
    out_dir = pathlib.Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    cases = [
        evaluate_case(rc, pathlib.Path(args.rust_dir) / rc.name, out_dir)
        for rc in sorted(pathlib.Path(args.ref_dir).iterdir())
        if rc.is_dir() and (pathlib.Path(args.rust_dir) / rc.name).is_dir()
    ]
    payload = {"all_passed": bool(cases) and all(c["passed"] for c in cases), "case_count": len(cases), "cases": cases}
    (out_dir / "bench_report.json").write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(payload, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
