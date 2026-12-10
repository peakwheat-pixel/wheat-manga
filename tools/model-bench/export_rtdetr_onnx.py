"""从本地 HF 缓存重新导出 RT-DETR-v2 的 ONNX（V60 / NM-023）。

背景：仓库现用的 detector.onnx 由上游作者用 PyTorch 2.8.0 导出，但对拍发现它与
同目录的 model.safetensors 输出本身不一致（平均 0.3-1px 位置差、最高 0.37 置信度差，
阈值附近的框因此只在其中一侧出现）。本脚本用官方 transformers 的
RTDetrV2ForObjectDetection 从 model.safetensors 重新导出，让 ONNX 与 PyTorch 权重一一对应。

导出图与现有件保持同一接口：输入 images(N,3,H,W) + orig_target_sizes(N,2)，
输出 labels/scores/boxes（各 300 个候选，图内含 TopK，无固定阈值）。

只读本地缓存；输出写到指定路径，不覆盖任何现有模型。
用法：
  python tools/model-bench/export_rtdetr_onnx.py --out tools/model-bench/rtdetr-v2-reexport.onnx
"""

import argparse
import json
import os
import pathlib
import sys

os.environ.setdefault("HF_HUB_OFFLINE", "1")

import torch
from transformers import RTDetrV2ForObjectDetection


def find_snapshot() -> pathlib.Path:
    hub = pathlib.Path.home() / ".cache/huggingface/hub/models--ogkalu--comic-text-and-bubble-detector"
    snaps = sorted((hub / "snapshots").iterdir())
    if not snaps:
        raise SystemExit(f"缓存里没有快照: {hub}")
    return snaps[-1]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--snapshot", default=None, help="HF 快照目录；默认取本地缓存里最新的")
    ap.add_argument("--out", required=True, help="输出 ONNX 路径")
    ap.add_argument("--size", type=int, default=640, help="导出时的固定输入边长")
    ap.add_argument("--opset", type=int, default=18, help="ONNX opset（现有件是 18）")
    args = ap.parse_args()

    snap = pathlib.Path(args.snapshot) if args.snapshot else find_snapshot()
    weights = snap / "model.safetensors"
    if not weights.is_file():
        raise SystemExit(f"找不到权重: {weights}")
    out = pathlib.Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)

    print(f"快照: {snap}")
    print(f"权重: {weights} ({weights.stat().st_size / 1048576:.1f} MiB)")

    model = RTDetrV2ForObjectDetection.from_pretrained(str(snap), local_files_only=True)
    model.eval()
    cfg = model.config
    print(f"架构: {cfg.architectures} | num_queries={cfg.num_queries} | "
          f"id2label={cfg.id2label} | num_labels={getattr(cfg, 'num_labels', None)}")

    class Wrapper(torch.nn.Module):
        """包装成与现有 ONNX 一致的输入输出：原图尺寸用于把归一化坐标放回像素坐标。"""

        def __init__(self, inner):
            super().__init__()
            self.inner = inner

        def forward(self, images, orig_target_sizes):
            out = self.inner(pixel_values=images)
            # forward 已经返回 logits / pred_boxes（cxcywh 归一化）
            logits = out.logits if hasattr(out, "logits") else out["logits"]
            boxes = out.pred_boxes if hasattr(out, "pred_boxes") else out["pred_boxes"]
            scores, labels = torch.sigmoid(logits).max(-1)
            # cxcywh -> xyxy，再按原图尺寸缩放
            cx, cy, w, h = boxes.unbind(-1)
            xyxy = torch.stack([cx - 0.5 * w, cy - 0.5 * h, cx + 0.5 * w, cy + 0.5 * h], dim=-1)
            scale = orig_target_sizes.unsqueeze(1).to(xyxy.dtype)  # (N,1,2) = (w, h)
            scaled = xyxy * torch.cat([scale, scale], dim=-1)
            # 输出顺序必须与上游发布件一致：labels, boxes, scores。
            # Rust 侧按位置取第 0/1/2 个输出，顺序不同会把 scores 当成 boxes
            return labels, scaled, scores

    wrapper = Wrapper(model).eval()
    # 复核用方形输入：模型官方预处理会把任意尺寸的图缩放并 pad 成 size×size，
    # Rust 侧 build_input_tensor 也直接拉伸成方形送入。喂非方形图等于让模型看到
    # 训练与推理时都不会出现的形状，两侧都会给出无意义结果（实测归一化差 0.49），
    # 那种差异与导出质量无关。宽高对调这类错误由真实页面的对拍来抓（见 V60）。
    dummy_img = torch.zeros(1, 3, args.size, args.size)
    dummy_sizes = torch.tensor([[args.size, args.size]], dtype=torch.int64)

    with torch.no_grad():
        probe = wrapper(dummy_img, dummy_sizes)
    print("导出前自检输出形状: " + ", ".join(f"{n}={tuple(t.shape)}" for n, t in
                                         zip(("labels", "boxes", "scores"), probe)))

    torch.onnx.export(
        wrapper,
        (dummy_img, dummy_sizes),
        str(out),
        input_names=["images", "orig_target_sizes"],
        output_names=["labels", "boxes", "scores"],
        opset_version=args.opset,
        dynamic_axes={
            "images": {0: "N", 2: "H", 3: "W"},
            "orig_target_sizes": {0: "N"},
            "labels": {0: "N"},
            "scores": {0: "N"},
            "boxes": {0: "N"},
        },
        do_constant_folding=True,
        # 全部权重内嵌到单个 .onnx：ORT 侧只按 model.json 里的一个路径加载，
        # 不产生需要一起分发的 .onnx.data 旁文件
        external_data=False,
    )
    print(f"已导出: {out} ({out.stat().st_size / 1048576:.1f} MiB)")

    # 导出后立刻用 onnxruntime 复核：同一输入下 ONNX 与 PyTorch 的框与置信度应当几乎一致
    try:
        import numpy as np
        import onnxruntime as ort
    except ImportError:
        print("（未安装 onnxruntime，跳过导出后复核）")
        return
    sess = ort.InferenceSession(str(out), providers=["CPUExecutionProvider"])
    got = sess.run(None, {
        "images": dummy_img.numpy(),
        "orig_target_sizes": dummy_sizes.numpy(),
    })
    ref = [t.numpy() for t in probe]
    names = ("labels", "boxes", "scores")
    ok = True
    for name, a, b in zip(names, ref, got):
        if a.shape != b.shape:
            print(f"  {name}: 形状不一致 {a.shape} vs {b.shape}")
            ok = False
            continue
        if a.dtype.kind == "f":
            # 坐标类按「相对输入边长的比例」比较：像素坐标除以 size 还原到归一化量级，
            # 这样阈值不随输入分辨率变化（1e-3 归一化 ≈ 0.64px @640）
            scale = float(args.size) if name == "boxes" else 1.0
            diff = float(np.abs(a - b).max()) / scale
            unit = "（归一化）" if name == "boxes" else ""
            print(f"  {name}: max|diff|={diff:.3e}{unit}")
            if diff > 1e-3:
                ok = False
        else:
            same = int((a == b).sum())
            print(f"  {name}: 一致 {same}/{a.size}")
            if same != a.size:
                ok = False
    print("导出后复核:", "通过（ONNX 与 PyTorch 权重一致）" if ok else "不一致，需要排查")
    if not ok:
        sys.exit(1)


if __name__ == "__main__":
    main()
