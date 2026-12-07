pub use crate::ai::detector_rle::*;

use crate::ai::traits::DetectedRegion;

#[derive(Debug, Clone)]
pub struct RawCandidate {
    pub class_id: usize,
    pub confidence: f32,
    pub bbox: [f32; 4], // 整页归一化 [x, y, w, h]
    pub local_bbox: [f32; 4], // 切片内归一化 [x, y, w, h]
    pub tile_y_offset: f32, // 切片起点占整页高度比例
    pub tile_y_scale: f32, // 切片高度占整页高度比例
    pub mask_288: Option<Vec<f32>>,
}

pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

pub fn bbox_iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let inter = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0])).max(0.0)
        * ((a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1])).max(0.0);
    let union = (a[2] * a[3]).max(0.0) + (b[2] * b[3]).max(0.0) - inter;
    if union <= 1e-9 { 0.0 } else { inter / union }
}

fn bbox_contained(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let inter = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let inter_y = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let min_area = (a[2].max(0.0) * a[3].max(0.0)).min(b[2].max(0.0) * b[3].max(0.0));
    if min_area <= 1e-9 || inter <= 0.0 || inter_y <= 0.0 { 0.0 } else { (inter * inter_y) / min_area }
}

/// 跨切片同类 NMS 与高包含率嵌套框去重
pub fn nms_candidates(mut items: Vec<RawCandidate>, iou_thresh: f32) -> Vec<RawCandidate> {
    items.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    let mut kept: Vec<RawCandidate> = Vec::new();
    for item in items {
        let suppressed = kept.iter().any(|k| {
            k.class_id == item.class_id
                && (bbox_iou(&k.bbox, &item.bbox) > iou_thresh || bbox_contained(&k.bbox, &item.bbox) >= 0.80)
        });
        if !suppressed { kept.push(item); }
    }
    kept
}

/// 计算 text 框落入任一 bubble 框的面积占比（默认 >= 0.80 判定为 in_bubble = true）
pub fn overlap_ratio_in_bubble(text_box: &[f32; 4], bubbles: &[RawCandidate], contain_ratio: f32) -> bool {
    let t_area = (text_box[2] * text_box[3]).max(1e-9);
    let tx2 = text_box[0] + text_box[2];
    let ty2 = text_box[1] + text_box[3];

    for b in bubbles {
        let bx2 = b.bbox[0] + b.bbox[2];
        let by2 = b.bbox[1] + b.bbox[3];
        let ix1 = text_box[0].max(b.bbox[0]);
        let iy1 = text_box[1].max(b.bbox[1]);
        let ix2 = tx2.min(bx2);
        let iy2 = ty2.min(by2);
        let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
        if inter / t_area >= contain_ratio {
            return true;
        }
    }
    false
}

/// 基于切片局部 288x288 掩膜 logits 提取外接多边形并映射回整页坐标系（归一化 0..1）
pub fn mask_to_polygon(
    mask_288: &[f32],
    local_bbox: &[f32; 4],
    tile_y_offset: f32,
    tile_y_scale: f32,
) -> Option<Vec<[f32; 2]>> {
    mask_to_polygon_sized(mask_288, 288, 288, local_bbox, tile_y_offset, tile_y_scale)
}

/// 基于任意 (mask_w, mask_h) 掩膜 logits 提取外接多边形并映射回整页坐标系
pub fn mask_to_polygon_sized(
    mask: &[f32],
    mask_w: usize,
    mask_h: usize,
    local_bbox: &[f32; 4],
    tile_y_offset: f32,
    tile_y_scale: f32,
) -> Option<Vec<[f32; 2]>> {
    if mask_w == 0 || mask_h == 0 || mask.len() != mask_w * mask_h {
        return None;
    }
    let wf = mask_w as f32;
    let hf = mask_h as f32;
    let x0 = ((local_bbox[0] * wf).floor() as isize).clamp(0, mask_w as isize - 1) as usize;
    let y0 = ((local_bbox[1] * hf).floor() as isize).clamp(0, mask_h as isize - 1) as usize;
    let x1 = (((local_bbox[0] + local_bbox[2]) * wf).ceil() as isize).clamp(1, mask_w as isize) as usize;
    let y1 = (((local_bbox[1] + local_bbox[3]) * hf).ceil() as isize).clamp(1, mask_h as isize) as usize;

    let mut left_pts = Vec::new();
    let mut right_pts = Vec::new();
    let step = ((y1 - y0) / 24).max(1);
    for y in (y0..y1).step_by(step) {
        let row = &mask[y * mask_w..(y + 1) * mask_w];
        let mut min_x = None;
        let mut max_x = None;
        for x in x0..x1 {
            if row[x] > -0.5 {
                if min_x.is_none() {
                    min_x = Some(x);
                }
                max_x = Some(x);
            }
        }
        if let (Some(lx), Some(rx)) = (min_x, max_x) {
            let local_yn = (y as f32 + 0.5) / hf;
            let page_yn = (tile_y_offset + local_yn * tile_y_scale).clamp(0.0, 1.0);
            left_pts.push([lx as f32 / wf, page_yn]);
            right_pts.push([(rx + 1) as f32 / wf, page_yn]);
        }
    }
    if left_pts.len() < 2 {
        return None;
    }
    right_pts.reverse();
    left_pts.extend(right_pts);
    Some(left_pts)
}

/// 利用分镜框 panel_index 对检测区域做阅读顺序排序（支持 RTL/LTR/条漫）
pub fn sort_regions_reading_order(regions: &mut [DetectedRegion], rtl: bool) {
    regions.sort_by(|a, b| {
        a.panel_index.unwrap_or(u32::MAX).cmp(&b.panel_index.unwrap_or(u32::MAX)).then_with(|| {
            ((a.bbox[1] * 12.0).round() as i32).cmp(&((b.bbox[1] * 12.0).round() as i32)).then_with(|| {
                if rtl { b.bbox[0].total_cmp(&a.bbox[0]) } else { a.bbox[0].total_cmp(&b.bbox[0]) }
            })
        })
    });
}

/// 生成长图垂直滑窗切片区间 `(y_start, height)`（末片不足 tile_h 时贴底回退并保持 128px 重叠不压扁）
pub fn compute_vertical_tiles(height: u32, tile_h: u32, overlap: u32) -> Vec<(u32, u32)> {
    if height <= tile_h || tile_h == 0 {
        return vec![(0, height)];
    }
    let th = tile_h.min(height).max(1);
    let step = th.saturating_sub(overlap).max(1);
    let mut out = Vec::new();
    let mut y = 0_u32;
    while y < height {
        let mut sy = y;
        let h = if sy + th >= height {
            sy = height - th;
            th
        } else {
            th
        };
        out.push((sy, h));
        if sy + h >= height {
            break;
        }
        y += step;
    }
    out
}
