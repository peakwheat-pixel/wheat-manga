"""开发期模型对拍量化评估脚本：对比 PyTorch 参考输出与 Rust 推理结果并执行强阈值验收。"""

import argparse
import hashlib
import json
import math
import pathlib
from typing import Any

import numpy as np
from PIL import Image, ImageFilter

from detector_preprocess import MAX_ABS_DIFF, PREPROCESS_FILES, compare_preprocess
from edge_compare import masks_union_bbox, save_edge_compare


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
        prev, dp[0] = dp[0], i
        for j, cb in enumerate(b, 1):
            cur = dp[j]
            dp[j] = prev if ca == cb else 1 + min(prev, dp[j], dp[j - 1])
            prev = cur
    return dp[-1]


def _luma(arr: np.ndarray) -> np.ndarray:
    return 0.299 * arr[:, :, 0] + 0.587 * arr[:, :, 1] + 0.114 * arr[:, :, 2]


def _ssim_region(la: np.ndarray, lb: np.ndarray, roi: np.ndarray | None = None, win: int = 11, stride: int = 4) -> float:
    c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
    h, w = la.shape
    if w < win or h < win:
        win, stride = max(1, min(w, h)), 1
    scores = []
    for y0 in range(0, h - win + 1, stride):
        for x0 in range(0, w - win + 1, stride):
            if roi is not None and not bool(roi[y0 + win // 2, x0 + win // 2]):
                continue
            pa = la[y0 : y0 + win, x0 : x0 + win]
            pb = lb[y0 : y0 + win, x0 : x0 + win]
            ma, mb = float(pa.mean()), float(pb.mean())
            va, vb = float(np.var(pa)), float(np.var(pb))
            cov = float(np.mean((pa - ma) * (pb - mb)))
            scores.append(((2 * ma * mb + c1) * (2 * cov + c2)) / ((ma ** 2 + mb ** 2 + c1) * (va + vb + c2)))
    return float(sum(scores) / max(len(scores), 1)) if scores else 1.0


def compute_inpaint_metrics(
    img_ref: Image.Image, img_rust: Image.Image, mask_img: Image.Image | None, dilate_px: int = 8
) -> dict[str, Any]:
    """掩膜区 PSNR / SSIM 与掩膜外像素改动数。缺少掩膜或尺寸不一致时无法评估，直接报错而不降级：
    任何「估一个数继续比」的回退都会让擦除门禁形同虚设"""
    if mask_img is None:
        raise ValueError("缺少 mask.png，无法评估擦除门禁")
    ref_rgb, rust_rgb = img_ref.convert("RGB"), img_rust.convert("RGB")
    if ref_rgb.size != rust_rgb.size:
        raise ValueError(f"擦除结果尺寸 {rust_rgb.size} 与参考 {ref_rgb.size} 不一致")
    a = np.asarray(ref_rgb, dtype=np.float64)
    b = np.asarray(rust_rgb, dtype=np.float64)
    la, lb = _luma(a), _luma(b)

    mse_full = float(np.mean((a - b) ** 2))
    psnr_full = 99.0 if mse_full < 1e-9 else 10.0 * math.log10((255.0 ** 2) / mse_full)
    ssim_full = _ssim_region(la, lb, None)

    m_pil = mask_img.convert("L")
    if m_pil.size != ref_rgb.size:
        raise ValueError(f"掩膜尺寸 {m_pil.size} 与参考图像 {ref_rgb.size} 不一致")
    m_raw = np.asarray(m_pil) > 127
    ksize = dilate_px * 2 + 1
    m_dil = np.asarray(m_pil.filter(ImageFilter.MaxFilter(ksize))) > 127
    if not np.any(m_dil):
        raise ValueError("mask.png 为空掩膜，该用例未实际检验擦除质量")

    outside_changed = int(np.sum(np.any(np.abs(a[~m_raw] - b[~m_raw]) > 0.5, axis=1))) if np.any(~m_raw) else 0
    mse_mask = float(np.mean((a[m_dil] - b[m_dil]) ** 2))
    psnr_mask = 99.0 if mse_mask < 1e-9 else 10.0 * math.log10((255.0 ** 2) / mse_mask)
    ssim_mask = _ssim_region(la, lb, m_dil)
    return {
        "psnr": round(psnr_full, 2),
        "ssim": round(ssim_full, 4),
        "psnr_mask": psnr_mask,
        "ssim_mask": ssim_mask,
        "outside_changed_px": outside_changed,
    }


def _load_timing(case_dir: pathlib.Path) -> dict[str, Any]:
    tp = case_dir / "timing.json"
    return json.loads(tp.read_text(encoding="utf-8")) if tp.is_file() else {}


def evaluate_case(
    ref_case: pathlib.Path,
    rust_case: pathlib.Path,
    out_dir: pathlib.Path,
    require_clean: bool = True,
    allow_cross_check_ref: bool = False,
) -> dict[str, Any]:
    ref_reg = json.loads((ref_case / "ref_regions.json").read_text(encoding="utf-8"))
    rust_reg = json.loads((rust_case / "regions.json").read_text(encoding="utf-8"))
    ious, box_cers, total_edits, total_chars = [], [], 0, 0
    exact_hits = 0  # 整框文本与参考一字不差的框数
    # 同一个预测框只能命中一个参考框，按重叠率从高到低分配。
    edges = sorted(((box_iou(rr["bbox"], ru["bbox"]), i, j)
                    for i, rr in enumerate(ref_reg) for j, ru in enumerate(rust_reg)), reverse=True)
    matches, used = {}, set()
    for score, i, j in edges:
        if score > 0 and i not in matches and j not in used:
            matches[i] = (score, rust_reg[j].get("source_text", ""))
            used.add(j)
    for i, rr in enumerate(ref_reg):
        best_iou, best_txt = matches.get(i, (0.0, ""))
        ious.append(best_iou)
        gt = rr.get("source_text", "")
        if gt:
            edits = levenshtein(gt, best_txt)
            total_edits += edits
            total_chars += len(gt)
            box_cers.append(edits / max(len(gt), 1))
            exact_hits += best_txt == gt

    ref_n, rust_n = len(ref_reg), len(rust_reg)
    count_match_rate = 1.0 if (ref_n == 0 and rust_n == 0) else max(0.0, 1.0 - abs(ref_n - rust_n) / max(ref_n, rust_n, 1))
    ref_has_clean = (ref_case / "ref_clean.png").is_file()
    rust_has_clean = (rust_case / "clean.png").is_file()
    has_clean = ref_has_clean and rust_has_clean
    inp = {"psnr": 0.0, "ssim": 0.0, "psnr_mask": 0.0, "ssim_mask": 0.0, "outside_changed_px": 0}
    inpaint_ok, inpaint_note = False, ""
    if has_clean:
        try:
            img_ref, img_rust = Image.open(ref_case / "ref_clean.png"), Image.open(rust_case / "clean.png")
            msk = Image.open(rust_case / "mask.png") if (rust_case / "mask.png").is_file() else None
            inp = compute_inpaint_metrics(img_ref, img_rust, msk, dilate_px=8)
        except (OSError, ValueError) as exc:
            inpaint_note = str(exc)
        else:
            inpaint_ok = inp["psnr_mask"] >= 35.0 and inp["ssim_mask"] >= 0.97 and inp["outside_changed_px"] == 0
            if not inpaint_ok:
                inpaint_note = f"掩膜区指标未达标 (psnr_mask={inp['psnr_mask']}, ssim_mask={inp['ssim_mask']}, outside_changed_px={inp['outside_changed_px']})"
            # 对比图按该页两侧全部掩膜的外接框裁剪：多框页也能看到每一处被擦除的文字，
            # Rust 侧多检出来的框同样被擦掉，也算在内
            whole = masks_union_bbox([r["bbox"] for r in ref_reg], [r["bbox"] for r in rust_reg])
            if whole:
                save_edge_compare(img_ref, img_rust, whole, out_dir / f"edge_compare_{ref_case.name}.png")
    elif require_clean and not has_clean:
        inpaint_note = "Rust 侧缺少擦除结果 clean.png" if ref_has_clean else "参考数据缺少 ref_clean.png"

    pre_diff, pre_note = compare_preprocess(ref_case, rust_case)
    # 只要有一侧导出了输入张量，就必须比对成功且不超过该检测器的门槛；长图页两侧都不导出，不受此项约束
    pre_limit = next((MAX_ABS_DIFF[kind] for kind, name in PREPROCESS_FILES.items()
                      if (ref_case / name).is_file() or (rust_case / name).is_file()), None)
    preprocess_ok = pre_limit is None or (pre_diff is not None and pre_diff <= pre_limit)
    if not preprocess_ok and not pre_note:
        pre_note = f"检测输入张量最大绝对差 {pre_diff} 超过门槛 {pre_limit}"

    # 检测参考必须是独立的 PyTorch 实现；ONNX Runtime 跑同一份 ONNX 只能算自比对，缺省不予验收
    t_rust, t_ref = _load_timing(rust_case), _load_timing(ref_case)
    ref_backend = t_ref.get("detector_reference_backend")
    independent_ref_ok = ref_backend == "pytorch" or allow_cross_check_ref
    reference_note = "" if independent_ref_ok else (
        f"检测参考不是独立的 PyTorch 实现（detector_reference_backend={ref_backend!r}），"
        "需重新生成参考数据，或仅调试时加 --allow-cross-check-ref"
    )

    mean_iou = sum(ious) / max(len(ious), 1) if ious else 1.0
    # 辅助指标（N29）：没匹配上的参考框按 0 计入 mean_iou 会把漏检误读成位置偏移。
    # 这里额外给出「只统计已匹配框」的均值与未匹配参考框个数；判定仍用 mean_iou，不改通过口径
    matched_ious = [score for score, _ in matches.values()]
    mean_iou_matched = round(sum(matched_ious) / len(matched_ious), 4) if matched_ious else None
    unmatched_ref = sum(1 for i in range(len(ref_reg)) if i not in matches)
    char_cer = (total_edits / total_chars) if total_chars > 0 else 0.0
    box_cer_mean = sum(box_cers) / max(len(box_cers), 1) if box_cers else 0.0
    mask_path = rust_case / "mask.png"
    mask_hash = hashlib.sha256(mask_path.read_bytes()).hexdigest() if mask_path.is_file() else None
    complete = bool(t_ref.get("complete") and t_rust.get("complete")
                    and t_ref.get("source_sha256") and t_ref["source_sha256"] == t_rust.get("source_sha256")
                    and mask_hash and t_ref.get("mask_sha256") == t_rust.get("mask_sha256") == mask_hash
                    and all(isinstance(t.get(k), (int, float)) and t[k] >= 0
                            for t in (t_ref, t_rust) for k in ("det_ms", "ocr_ms", "lama_ms", "total_ms")))
    passed = (
        independent_ref_ok and (complete or not require_clean)
        and count_match_rate >= 0.98
        and mean_iou >= 0.95
        and (not require_clean or (ref_has_clean and rust_has_clean))
        and ((not ref_has_clean) or rust_has_clean)
        and ((not has_clean) or inpaint_ok)
        and preprocess_ok
    )
    return {
        "case": ref_case.name, "complete": complete, "ref_count": ref_n, "rust_count": rust_n,
        "count_match_rate": round(count_match_rate, 4), "mean_iou": round(mean_iou, 4),
        # 辅助指标：只统计已匹配框的重合度均值 + 未匹配的参考框个数（漏检），不改 passed 判定
        "mean_iou_matched": mean_iou_matched, "unmatched_ref": unmatched_ref,
        "cer_diff": round(char_cer, 4), "cer_box_mean": round(box_cer_mean, 4),
        "ocr_edits": total_edits, "ocr_chars": total_chars,
        "ocr_exact": exact_hits, "ocr_boxes": len(box_cers),
        "exact_match_ratio": round(exact_hits / len(box_cers), 4) if box_cers else None,
        "preprocess_max_abs_diff": pre_diff, "preprocess_note": pre_note, "preprocess_ok": preprocess_ok,
        **inp, "rust_ms": t_rust.get("total_ms"), "ref_ms": t_ref.get("total_ms"),
        "detector_reference_backend": ref_backend, "independent_detector_reference": ref_backend == "pytorch",
        "inpaint_ok": inpaint_ok, "inpaint_note": inpaint_note, "reference_note": reference_note, "passed": passed,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="wheat-translator 模型对拍评估")
    parser.add_argument("--ref-dir", required=True)
    parser.add_argument("--rust-dir", required=True)
    parser.add_argument("--out-dir", required=True)
    parser.add_argument("--min-cases", type=int, default=15)
    parser.add_argument("--allow-missing-clean", action="store_true", help="参考数据未生成擦除底图时放行（仅做检测 / OCR 对拍）")
    parser.add_argument("--allow-cross-check-ref", action="store_true", help="放行非 PyTorch 的检测参考（如 ONNX Runtime 自比对）；仅供本地调试，不能作为验收依据")
    args = parser.parse_args()
    out_dir = pathlib.Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    cases = []
    for rc in sorted(pathlib.Path(args.ref_dir).iterdir()):
        if not rc.is_dir():
            continue
        rust_case = pathlib.Path(args.rust_dir) / rc.name
        if not (rust_case / "regions.json").is_file():
            cases.append({
                "case": rc.name, "ref_count": 0, "rust_count": 0, "count_match_rate": 0.0,
                "mean_iou": 0.0, "mean_iou_matched": None, "unmatched_ref": None,
                "cer_diff": 1.0, "cer_box_mean": 1.0, "ocr_edits": 0,
                "ocr_chars": 0, "ocr_exact": 0, "ocr_boxes": 0, "exact_match_ratio": 0.0,
                "psnr": 0.0, "ssim": 0.0, "psnr_mask": 0.0, "ssim_mask": 0.0,
                "preprocess_max_abs_diff": None, "preprocess_note": "Rust 侧没有输出", "preprocess_ok": False,
                "outside_changed_px": 0, "rust_ms": None, "ref_ms": None, "passed": False,
                "missing_rust_output": True,
            })
            continue
        cases.append(evaluate_case(
            rc, rust_case, out_dir,
            require_clean=not args.allow_missing_clean,
            allow_cross_check_ref=args.allow_cross_check_ref,
        ))
    tot_edits = sum(c["ocr_edits"] for c in cases)
    tot_chars = sum(c["ocr_chars"] for c in cases)
    dataset_cer = tot_edits / tot_chars if tot_chars else None
    tot_exact, tot_boxes = sum(c["ocr_exact"] for c in cases), sum(c["ocr_boxes"] for c in cases)
    exact_match_ratio = tot_exact / tot_boxes if tot_boxes else None
    # 两侧都导出了检测输入张量的用例才参与比较；差值超过该检测器门槛的页已在 evaluate_case 里判为不通过
    pre_diffs = [c["preprocess_max_abs_diff"] for c in cases if c["preprocess_max_abs_diff"] is not None]
    preprocess_max_abs_diff = max(pre_diffs) if pre_diffs else None
    min_psnr_m = min((c["psnr_mask"] for c in cases if c["psnr_mask"] > 0), default=0.0)
    min_ssim_m = min((c["ssim_mask"] for c in cases if c["ssim_mask"] > 0), default=0.0)
    languages = {}
    for lang in ("ja", "ko"):
        rows = [c for c in cases if c["case"].startswith("kr_") == (lang == "ko")]
        chars = sum(c["ocr_chars"] for c in rows)
        edits = sum(c["ocr_edits"] for c in rows)
        languages[lang] = {"chars": chars, "edits": edits, "cer": edits / chars if chars else None,
                           "agreement": max(0, 1 - edits / chars) if chars else None}
    debug = args.allow_missing_clean or args.allow_cross_check_ref or args.min_cases < 15
    checks_ok = len(cases) >= args.min_cases and all(c["passed"] for c in cases)
    all_ok = (not debug and checks_ok and all(v["chars"] for v in languages.values())
              and dataset_cer is not None and dataset_cer <= 0.005)
    payload = {
        "all_passed": all_ok, "debug": debug, "checks_passed": checks_ok, "languages": languages,
        "case_count": len(cases),
        "dataset_cer_diff": dataset_cer,
        "total_ocr_edits": tot_edits,
        "total_ref_chars": tot_chars,
        "total_ocr_exact": tot_exact,
        "total_ocr_boxes": tot_boxes,
        "exact_match_ratio": exact_match_ratio,
        "preprocess_max_abs_diff": preprocess_max_abs_diff,
        "preprocess_compared_cases": len(pre_diffs),
        "preprocess_notes": [f"{c['case']}: {c['preprocess_note']}" for c in cases if c["preprocess_note"]],
        "preprocess_max_abs_diff_limits": MAX_ABS_DIFF,
        "min_psnr_mask": min_psnr_m,
        "min_ssim_mask": min_ssim_m,
        "missing_clean_allowed": args.allow_missing_clean,
        "cross_check_ref_allowed": args.allow_cross_check_ref,
        "cases": cases,
    }
    (out_dir / "bench_report.json").write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(payload, ensure_ascii=False, indent=2))
    if not (checks_ok if debug else all_ok):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
