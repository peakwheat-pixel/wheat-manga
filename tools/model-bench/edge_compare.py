"""擦除质量的并排对比图：左侧参考、右侧 Rust，整数倍放大（裁剪区域过大时等比缩小）。"""

import pathlib

from PIL import Image

MARGIN_PX = 16
MAX_ZOOM = 4
# 对比图每一侧的最长边上限。整页文字分散时全部掩膜的外接框可能覆盖大半页，固定放大 4 倍会生成巨图
MAX_SIDE_PX = 2048


def union_bbox(boxes: list[list[float]]) -> list[float] | None:
    """一组归一化框 (x, y, w, h) 的外接框；没有框时返回 None"""
    if not boxes:
        return None
    x0 = min(b[0] for b in boxes)
    y0 = min(b[1] for b in boxes)
    x1 = max(b[0] + b[2] for b in boxes)
    y1 = max(b[1] + b[3] for b in boxes)
    return [x0, y0, x1 - x0, y1 - y0]


def masks_union_bbox(ref_boxes: list[list[float]], rust_boxes: list[list[float]]) -> list[float] | None:
    """两侧全部掩膜的外接框。Rust 侧多检出来的框也要算：那一处同样被擦掉，对比图里要能看到"""
    return union_bbox(list(ref_boxes) + list(rust_boxes))


def crop_rect(bbox: list[float], size: tuple[int, int]) -> tuple[int, int, int, int]:
    """外接框换算成像素并向四周外扩边距，裁剪区域限制在图像内"""
    w, h = size
    x0, y0 = max(0, int(bbox[0] * w) - MARGIN_PX), max(0, int(bbox[1] * h) - MARGIN_PX)
    x1, y1 = min(w, int((bbox[0] + bbox[2]) * w) + MARGIN_PX), min(h, int((bbox[1] + bbox[3]) * h) + MARGIN_PX)
    return x0, y0, x1, y1


def fit_zoom(crop_w: int, crop_h: int) -> tuple[float, int, int]:
    """返回 (显示倍率, 输出宽, 输出高)：整数倍放大且不超过 MAX_ZOOM；裁剪区域超过 MAX_SIDE_PX 时等比缩小到上限。
    放大只取整数倍，非整数倍的最近邻放大会让边缘出现本来没有的锯齿"""
    longest = max(1, crop_w, crop_h)
    zoom = max(1, min(MAX_ZOOM, MAX_SIDE_PX // longest))
    if zoom == 1 and longest > MAX_SIDE_PX:
        ratio = MAX_SIDE_PX / longest
        return ratio, round(crop_w * ratio), round(crop_h * ratio)
    return zoom, crop_w * zoom, crop_h * zoom


def save_edge_compare(ref_img: Image.Image, rust_img: Image.Image, bbox: list[float], out_path: pathlib.Path) -> None:
    """按 `bbox`（整页全部掩膜的外接框）裁剪后放大并排保存"""
    x0, y0, x1, y1 = crop_rect(bbox, ref_img.size)
    zoom, w, h = fit_zoom(x1 - x0, y1 - y0)
    resample = Image.Resampling.NEAREST if zoom >= 1 else Image.Resampling.BOX
    c1 = ref_img.crop((x0, y0, x1, y1)).resize((w, h), resample)
    c2 = rust_img.crop((x0, y0, x1, y1)).resize((w, h), resample)
    canvas = Image.new("RGB", (w * 2 + 8, h), (240, 240, 240))
    canvas.paste(c1, (0, 0))
    canvas.paste(c2, (w + 8, 0))
    canvas.save(out_path)
