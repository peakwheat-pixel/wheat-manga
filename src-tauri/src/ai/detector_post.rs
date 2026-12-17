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

#[derive(Clone, Copy)]
struct TotalF32(f32);

impl PartialEq for TotalF32 {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0).is_eq()
    }
}
impl Eq for TotalF32 {}
impl PartialOrd for TotalF32 {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for TotalF32 {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

fn safe_row_bucket(y: f32, scale: f32) -> i32 {
    if y.is_finite() {
        (y * scale).round().clamp(i32::MIN as f32, i32::MAX as f32) as i32
    } else if y.is_sign_negative() {
        i32::MIN
    } else {
        i32::MAX
    }
}

/// 利用分镜框 panel_index 对检测区域做阅读顺序排序（无分镜气泡按 y 锚点归位，不甩到页尾）
/// 使用单元素全序键（sort_by_key），严格满足全序性，避免比较器成环触发 Rust 排序 panic
pub fn sort_regions_reading_order(regions: &mut [DetectedRegion], rtl: bool) {
    let mut panel_top_y = std::collections::HashMap::<u32, f32>::new();
    let mut panel_anchor_x = std::collections::HashMap::<u32, f32>::new();
    for r in regions.iter() {
        if let Some(p) = r.panel_index {
            panel_top_y
                .entry(p)
                .and_modify(|y| if r.bbox[1].total_cmp(y).is_lt() { *y = r.bbox[1]; })
                .or_insert(r.bbox[1]);
            panel_anchor_x
                .entry(p)
                .and_modify(|x| {
                    let take = if rtl { r.bbox[0].total_cmp(x).is_gt() } else { r.bbox[0].total_cmp(x).is_lt() };
                    if take { *x = r.bbox[0]; }
                })
                .or_insert(r.bbox[0]);
        }
    }
    let row_scale = if rtl { 12.0 } else { 24.0 };
    let x_key = |x: f32| TotalF32(if rtl { -x } else { x });
    regions.sort_by_key(|r| {
        let ay = r.panel_index.and_then(|p| panel_top_y.get(&p).copied()).unwrap_or(r.bbox[1]);
        let ax = r.panel_index.and_then(|p| panel_anchor_x.get(&p).copied()).unwrap_or(r.bbox[0]);
        let group_id = match r.panel_index {
            Some(p) => (0_u8, p),
            None => (1_u8, 0),
        };
        (
            safe_row_bucket(ay, 24.0),
            x_key(ax),
            TotalF32(ay),
            group_id,
            safe_row_bucket(r.bbox[1], row_scale),
            x_key(r.bbox[0]),
            TotalF32(r.bbox[1]),
        )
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

    #[test]
    fn mixed_panel_and_unpaneled_regions_keep_total_order_without_panic() {
        // 回归：旧比较器在同分镜两框 + 同 y 无分镜框（反例 1）以及同行桶双分镜 + 无分镜（反例 2）会成环 panic
        let base = vec![
            reg(Some(0), 0.80, 0.10), reg(Some(0), 0.20, 0.30), reg(None, 0.50, 0.10),
            reg(Some(1), 0.70, 0.21), reg(Some(2), 0.30, 0.19), reg(None, 0.50, 0.20),
            reg(Some(1), 0.15, 0.45), reg(Some(2), 0.85, 0.42), reg(None, 0.40, 0.205),
            reg(Some(3), 0.60, 0.60), reg(Some(3), 0.10, 0.75), reg(None, 0.35, 0.60),
            reg(Some(0), 0.55, 0.12), reg(None, 0.50, 0.10), reg(None, f32::NAN, 0.50),
        ];
        for rtl in [false, true] {
            let mut items = base.clone();
            // 扩充到 30+ 项同时覆盖 smallsort 与 driftsort 分支
            items.extend(base.iter().cloned());
            sort_regions_reading_order(&mut items, rtl);
            // 同一分镜内的气泡必须保持连续，不被无分镜气泡切开
            let mut seen = std::collections::HashSet::new();
            let mut prev_panel: Option<u32> = None;
            for r in &items {
                if r.panel_index != prev_panel {
                    if let Some(p) = r.panel_index {
                        assert!(seen.insert(p), "分镜 {p} 被拆散 (rtl={rtl})");
                    }
                    prev_panel = r.panel_index;
                }
            }
        }
    }

    #[test]
    fn rtl_same_row_panels_order_right_to_left() {
        let mut items = vec![
            reg(Some(1), 0.10, 0.10),
            reg(Some(0), 0.70, 0.10),
            reg(Some(0), 0.60, 0.25),
            reg(None, 0.45, 0.10),
        ];
        sort_regions_reading_order(&mut items, true);
        let panels: Vec<Option<u32>> = items.iter().map(|r| r.panel_index).collect();
        assert_eq!(panels, vec![Some(0), Some(0), None, Some(1)]);
    }
}
