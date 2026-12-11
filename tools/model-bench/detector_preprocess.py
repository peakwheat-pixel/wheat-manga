"""检测预处理的参考实现、导出与比较。

Rust 侧（`model_bench_export.rs`）与参考侧（`gen_pytorch_ref.py`）各自导出一份送进检测模型的输入张量，
`bench.py` 用 `compare_preprocess` 逐元素比较得到 `preprocess_max_abs_diff`。
此前两侧各写一份预处理，缩放插值与归一化是否逐像素对齐，只能从端到端指标的下降间接推断。

torch 只在真正计算预处理张量时才导入：bench.py 只用到常量与比较函数，不必加载它。
"""

import inspect
import pathlib
import time

import numpy as np

INPUT_SIZE = 1152
RTDETR_INPUT_SIZE = 640
MEAN = (0.485, 0.456, 0.406)
STD = (0.229, 0.224, 0.225)
# 高宽比超过这个值的页会被切成条带分别推理（见 Rust 侧 compute_vertical_tiles）
LONG_IMAGE_RATIO = 4.0
# 各检测器的输入张量文件名；一次对拍只会用到其中一个，`compare_preprocess` 按目录里实际存在的那个比较
PREPROCESS_FILES = {"rfdetr-seg-2xl": "preprocess_detector.npy", "rtdetr-v2": "preprocess_rtdetr.npy"}
PREPROCESS_FILE = PREPROCESS_FILES["rfdetr-seg-2xl"]
# 输入张量逐元素最大绝对差的门槛（bench.py 并入每页的 passed）。
# RT-DETR 的张量取值 0..1：2026-12-09 在 13 张黄金页上实测最大 4.8e-5（Rust 两遍 f32 累加与 torch 抗锯齿实现的舍入差），
# 门槛取约 2 倍余量；插值方式或相位不对齐时的差在 1e-2 以上，拦得住。
# 主力 RF-DETR：2026-12-10 用 CPU 参考预处理实测 13 张黄金页，
# 最大绝对差 3.38e-4（分布在 3.0e-4–3.4e-4，同样是两侧抗锯齿缩放的舍入差），门槛取 2e-3 留约 6 倍余量。
# 此前是 1e-2（无实测依据的宽松值，比实测宽 30 倍），本次按实测收紧。
MAX_ABS_DIFF = {"rfdetr-seg-2xl": 2e-3, "rtdetr-v2": 1e-4}


def detector_preprocess(tile, size: int = INPUT_SIZE) -> np.ndarray:
    """送进 RF-DETR 的输入张量：抗锯齿双线性缩放到 size×size（RGB 取值 0..1），再按 ImageNet 均值 / 标准差归一化。
    返回形状 (1, 3, size, size) 的 float32，与 `_rfdetr_tile` 原先内联的计算逐步相同"""
    import torch
    import torch.nn.functional as F

    t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
    arr = F.interpolate(t_in, size=(size, size), mode="bilinear", align_corners=False, antialias=True)[0].permute(1, 2, 0).numpy()
    mean = np.array(MEAN, np.float32)
    std = np.array(STD, np.float32)
    return np.ascontiguousarray(((arr - mean) / std).transpose(2, 0, 1)[None])


def rtdetr_preprocess(tile, size: int = RTDETR_INPUT_SIZE) -> np.ndarray:
    """送进 RT-DETR 的输入张量：抗锯齿双线性缩放到 size×size，RGB 取值 0..1，不做归一化
    （该模型 preprocessor_config.json 里 `do_normalize=false`）。返回形状 (1, 3, size, size) 的 float32，
    与 Rust `detector_rtdetr::build_input_tensor` 对应"""
    import torch
    import torch.nn.functional as F

    t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
    return F.interpolate(t_in, size=(size, size), mode="bilinear", align_corners=False, antialias=True).numpy()


def is_long_image(img) -> bool:
    return img.height / max(1, img.width) > LONG_IMAGE_RATIO


def default_input_size(detector: str) -> int:
    return RTDETR_INPUT_SIZE if detector == "rtdetr-v2" else INPUT_SIZE


def export_preprocess_tensor(img, case_out: pathlib.Path, size: int | None = None, detector: str = "rfdetr-seg-2xl") -> bool:
    """把整页作为一张输入送进模型的页的预处理张量存成 .npy，返回是否导出。
    长图会被切片，两侧的切片边界不保证逐像素对应，不导出。`size` 缺省取该检测器的输入尺寸"""
    if is_long_image(img):
        return False
    size = size or default_input_size(detector)
    tensor = rtdetr_preprocess(img, size) if detector == "rtdetr-v2" else detector_preprocess(img, size)
    np.save(case_out / PREPROCESS_FILES[detector], tensor)
    return True


def run_reference_detector(detect, img, case_out: pathlib.Path, detector: str, backend: str):
    """RF-DETR 的独立加载器在调用模型时提供张量，推理计时结束后再写入磁盘。"""
    capture = False
    if detector == "rfdetr-seg-2xl" and backend == "pytorch":
        input_path = case_out / PREPROCESS_FILE
        input_path.unlink(missing_ok=True)
        if not is_long_image(img):
            try:
                capture = "capture_input" in inspect.signature(detect).parameters
            except (TypeError, ValueError):
                pass  # 兼容只提供 detect(img) 的自定义加载器
    else:
        export_preprocess_tensor(img, case_out, detector=detector)

    inputs = []
    start = time.perf_counter()
    detections = detect(img, capture_input=inputs.append) if capture else detect(img)
    elapsed_ms = int((time.perf_counter() - start) * 1000)
    if capture:
        if len(inputs) != 1:
            raise ValueError(f"{case_out.name} 整页检测应采集一份 RF-DETR 入模张量，实际收到 {len(inputs)} 份")
        np.save(input_path, inputs[0].detach().cpu().numpy())
    return detections, elapsed_ms


def compare_preprocess(ref_case: pathlib.Path, rust_case: pathlib.Path) -> tuple[float | None, str]:
    """两侧导出的检测预处理张量逐元素比较，返回 (最大绝对误差, 备注)。
    两侧都没有导出（长图页）时返回 (None, "")；只有一侧导出了，或形状不一致，属于导出有误：前者写进备注，
    后者直接报错——任何「估一个数继续比」的回退都会让这道检查形同虚设"""
    for name in PREPROCESS_FILES.values():
        ref_p, rust_p = ref_case / name, rust_case / name
        if not ref_p.is_file() and not rust_p.is_file():
            continue
        if not ref_p.is_file() or not rust_p.is_file():
            return None, f"只有一侧导出了 {name}"
        a, b = np.load(ref_p), np.load(rust_p)
        if a.shape != b.shape:
            raise ValueError(f"检测预处理张量形状不一致：参考 {a.shape}，Rust {b.shape}")
        return float(np.max(np.abs(a.astype(np.float64) - b.astype(np.float64)))), ""
    return None, ""
