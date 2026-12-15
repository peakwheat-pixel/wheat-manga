pub use crate::ai::detector_rle::*;

use crate::ai::traits::DetectedRegion;
use crate::error::{AppError, AppResult};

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

/// 读取 RF-DETR 输出张量前校验维度（dets `[1,Q,4]`、labels `[1,Q,C]`、masks `[1,Q,H,W]`）：
/// 权重与代码预期不一致时返回可读错误，而不是索引越界 panic。返回 query 数 Q。
///
/// 类别维 C 只要求 `>= num_thresholds`（阈值数组覆盖的类别数），不要求相等：
/// 模型的分类头可能比 `model.json` 声明的类名多出通道（当前主力权重就是 C=5、类名 4 个），
/// 多出来的通道不参与判定，但也不能因此判定整个输出不合法
pub fn check_rfdetr_output_shapes(dets: &[usize], labels: &[usize], masks: &[usize], num_thresholds: usize) -> AppResult<usize> {
    let n = dets.get(1).copied().unwrap_or(300);
    let labels_ok = labels.len() == 3 && labels[0] == 1 && labels.get(1) == Some(&n) && labels[2] >= num_thresholds;
    if dets.len() != 3 || dets[0] != 1 || dets[2] != 4 || !labels_ok || masks.len() != 4 || masks[0] != 1 || masks.get(1) != Some(&n) {
        return Err(AppError::Validation(format!("RF-DETR 输出维度与预期不符: dets={dets:?} labels={labels:?} masks={masks:?}")));
    }
    Ok(n)
}

/// 读取 RT-DETR-v2 输出张量前校验维度（labels / scores `[1,Q]`、boxes `[1,Q,4]`）。返回 query 数 Q
pub fn check_rtdetr_output_shapes(labels: &[usize], scores: &[usize], boxes: &[usize]) -> AppResult<usize> {
    let n = labels.get(1).copied().unwrap_or(300);
    let same_q = |s: &[usize]| s.len() == 2 && s[0] == 1 && s[1] == n;
    if labels.len() != 2 || labels[0] != 1 || !same_q(scores) || boxes.len() != 3 || boxes[0] != 1 || boxes[1] != n || boxes[2] != 4 {
        return Err(AppError::Validation(format!("RT-DETR 输出维度与预期不符: labels={labels:?} scores={scores:?} boxes={boxes:?}")));
    }
    Ok(n)
}

/// `model.json` 的 `tile_overlap` 钳制到 16..=512，且不超过输入边长的一半：0 会让切片没有重叠、NMS 失效
pub fn clamp_tile_overlap(raw: Option<u64>, input_size: u32) -> u32 {
    (raw.unwrap_or(128).clamp(16, 512) as u32).min(input_size / 2)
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

/// 利用分镜框 panel_index 对检测区域做阅读顺序排序（无分镜气泡按 y 锚点归位，不甩到页尾）
pub fn sort_regions_reading_order(regions: &mut [DetectedRegion], rtl: bool) {
    let mut panel_top_y = std::collections::HashMap::<u32, f32>::new();
    for r in regions.iter() {
        if let Some(p) = r.panel_index {
            panel_top_y
                .entry(p)
                .and_modify(|y| *y = y.min(r.bbox[1]))
                .or_insert(r.bbox[1]);
        }
    }
    let anchor = |r: &DetectedRegion| {
        r.panel_index
            .and_then(|p| panel_top_y.get(&p).copied())
            .unwrap_or(r.bbox[1])
    };
    let row_scale = if rtl { 12.0 } else { 24.0 };
    regions.sort_by(|a, b| {
        if a.panel_index.is_some() && a.panel_index == b.panel_index {
            return ((a.bbox[1] * row_scale).round() as i32)
                .cmp(&((b.bbox[1] * row_scale).round() as i32))
                .then_with(|| if rtl { b.bbox[0].total_cmp(&a.bbox[0]) } else { a.bbox[0].total_cmp(&b.bbox[0]) });
        }
        let ay = anchor(a);
        let by = anchor(b);
        ((ay * 24.0).round() as i32)
            .cmp(&((by * 24.0).round() as i32))
            .then_with(|| match (a.panel_index, b.panel_index) {
                (Some(pa), Some(pb)) => pa.cmp(&pb),
                _ => ay.total_cmp(&by),
            })
            .then_with(|| if rtl { b.bbox[0].total_cmp(&a.bbox[0]) } else { a.bbox[0].total_cmp(&b.bbox[0]) })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(panel: Option<u32>, x: f32, y: f32) -> DetectedRegion {
        DetectedRegion {
            bbox: [x, y, 0.1, 0.05], polygon: None, mask_rle: None,
            panel_index: panel, in_bubble: true, is_sfx: false, confidence: 0.9,
        }
    }

    #[test]
    fn unpaneled_bubbles_sort_by_y_anchor_instead_of_jumping_to_end() {
        let mut items = vec![
            reg(Some(0), 0.2, 0.46),
            reg(Some(0), 0.5, 0.56),
            reg(None, 0.3, 0.95),
            reg(None, 0.3, 0.16),
        ];
        sort_regions_reading_order(&mut items, false);
        let ys: Vec<(Option<u32>, i32)> = items.iter().map(|r| (r.panel_index, (r.bbox[1] * 100.0) as i32)).collect();
        assert_eq!(ys, vec![(None, 16), (Some(0), 46), (Some(0), 56), (None, 95)]);
    }
}
