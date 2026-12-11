"""独立 PyTorch RF-DETR-seg 2XL 加载器入口，供 `gen_pytorch_ref.py --rfdetr-pt-loader rfdetr_pt_loader:load` 调用。"""

import importlib
import os
import pathlib
import sys

import numpy as np
import torch
import torch.nn.functional as F

from detector_preprocess import INPUT_SIZE, MEAN, STD
from gen_pytorch_ref import _tiled_detect

THRESHOLDS = (0.35, 0.20, 0.50, 0.50)


def _resolve_weights_path() -> pathlib.Path:
    for key in ("NM_RFDETR_PT_WEIGHTS", "NM_SMOKE_RFDETR_WEIGHTS"):
        val = os.environ.get(key, "").strip()
        if val:
            p = pathlib.Path(val)
            if p.is_file():
                return p
    raise FileNotFoundError(
        "未找到 PyTorch RF-DETR 权重文件：请设置环境变量 NM_RFDETR_PT_WEIGHTS 指向本地 .safetensors 文件"
    )


def _import_load_model():
    extra = os.environ.get("NM_RFDETR_PY_DIR", "").strip()
    if extra and extra not in sys.path:
        sys.path.insert(0, extra)
    for mod_name in ("upstream_load_model", "rfdetr_model"):
        try:
            mod = importlib.import_module(mod_name)
            if hasattr(mod, "load_model"):
                return mod.load_model
        except ImportError:
            continue
    raise ImportError(
        "未找到独立 PyTorch RF-DETR 模型定义模块（upstream_load_model），请将其所在目录加入 PYTHONPATH 或设置 NM_RFDETR_PY_DIR"
    )


def load(device: torch.device):
    weights = _resolve_weights_path()
    load_model = _import_load_model()
    wrapper = load_model(weights)
    model = wrapper.model.model.eval().to(device)
    mean = torch.tensor(MEAN, device=device).reshape(1, 3, 1, 1)
    std = torch.tensor(STD, device=device).reshape(1, 3, 1, 1)
    th = torch.tensor(THRESHOLDS, device=device)

    @torch.inference_mode()
    def infer_tile(tile, capture_input):
        pixels = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None].to(device) / 255.0
        resized = F.interpolate(pixels, size=(INPUT_SIZE, INPUT_SIZE), mode="bilinear", align_corners=False, antialias=True)
        model_input = (resized - mean) / std
        if capture_input is not None:
            capture_input(model_input)
        res = model(model_input)
        probs = res["pred_logits"][0, :, :4].sigmoid()
        score, cls_ids = probs.masked_fill(probs < th, -1).max(-1)
        out = []
        for label, sc, box in zip(cls_ids.cpu().tolist(), score.cpu().tolist(), res["pred_boxes"][0].cpu().tolist()):
            if sc < 0 or label not in (0, 1):
                continue
            cx, cy, w, h = box
            x0, y0 = max(0.0, cx - w * 0.5), max(0.0, cy - h * 0.5)
            x1, y1 = min(1.0, cx + w * 0.5), min(1.0, cy + h * 0.5)
            if x1 > x0 and y1 > y0:
                out.append((int(label), float(sc), [x0, y0, x1 - x0, y1 - y0]))
        return out

    def detect(img, *, capture_input=None):
        return _tiled_detect(img, INPUT_SIZE, lambda tile: infer_tile(tile, capture_input))

    return detect
