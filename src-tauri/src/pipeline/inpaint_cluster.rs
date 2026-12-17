//! 气泡簇局部 ROI 合并与裁剪擦除：对大/长图仅在带充足上下文边距的气泡簇上运行 LaMa，跳过大面积空白背景。

use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer};
use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};

const CONTEXT_PAD_PX: u32 = 128;
const MERGE_GAP_PX: u32 = 64;
const MIN_CLUSTER_SIDE: u32 = 256;
const MAX_CLUSTER_AREA_RATIO_PCT: u64 = 65;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl PixelRect {
    pub(crate) fn width(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    pub(crate) fn height(self) -> u32 {
        self.y1.saturating_sub(self.y0)
    }

    pub(crate) fn area(self) -> u64 {
        (self.width() as u64) * (self.height() as u64)
    }

    fn intersects_with_gap(self, other: Self, gap: u32) -> bool {
        self.x0 <= other.x1.saturating_add(gap)
            && other.x0 <= self.x1.saturating_add(gap)
            && self.y0 <= other.y1.saturating_add(gap)
            && other.y0 <= self.y1.saturating_add(gap)
    }

    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    fn contains_point(self, x: u32, y: u32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

fn expand_to_min_side(rect: PixelRect, img_w: u32, img_h: u32, min_side: u32) -> PixelRect {
    let target_w = min_side.min(img_w);
    let target_h = min_side.min(img_h);
    let (mut x0, mut x1) = (rect.x0, rect.x1);
    if x1.saturating_sub(x0) < target_w {
        let need = target_w - x1.saturating_sub(x0);
        let left = need / 2;
        x0 = x0.saturating_sub(left);
        x1 = (x0 + target_w).min(img_w);
        x0 = x1.saturating_sub(target_w);
    }
    let (mut y0, mut y1) = (rect.y0, rect.y1);
    if y1.saturating_sub(y0) < target_h {
        let need = target_h - y1.saturating_sub(y0);
        let top = need / 2;
        y0 = y0.saturating_sub(top);
        y1 = (y0 + target_h).min(img_h);
        y0 = y1.saturating_sub(target_h);
    }
    PixelRect { x0, y0, x1, y1 }
}

/// 根据目标气泡与实际掩膜计算紧凑上下文 ROI 簇；若合并面积占比超过 65% 返回 None（走整图/常规分块）
pub(crate) fn plan_inpaint_clusters(
    w: u32,
    h: u32,
    effective_mask: &MaskBuffer,
    targets: &[&RegionItem],
    extra_pad: u32,
) -> Option<Vec<PixelRect>> {
    if w == 0 || h == 0 || targets.is_empty() {
        return None;
    }
    let pad = CONTEXT_PAD_PX.saturating_add(extra_pad);
    let mut rects: Vec<PixelRect> = Vec::with_capacity(targets.len());
    for r in targets {
        let bx = if r.bbox_x.is_finite() { r.bbox_x.clamp(0.0, 1.0) } else { 0.0 };
        let by = if r.bbox_y.is_finite() { r.bbox_y.clamp(0.0, 1.0) } else { 0.0 };
        let bw = if r.bbox_w.is_finite() { r.bbox_w.clamp(0.0, 1.0) } else { 0.0 };
        let bh = if r.bbox_h.is_finite() { r.bbox_h.clamp(0.0, 1.0) } else { 0.0 };
        let x0 = ((bx as f32 * w as f32).floor() as u32).saturating_sub(pad);
        let y0 = ((by as f32 * h as f32).floor() as u32).saturating_sub(pad);
        let x1 = (((bx + bw) as f32 * w as f32).ceil() as u32).saturating_add(pad).min(w);
        let y1 = (((by + bh) as f32 * h as f32).ceil() as u32).saturating_add(pad).min(h);
        if x1 > x0 && y1 > y0 {
            rects.push(expand_to_min_side(PixelRect { x0, y0, x1, y1 }, w, h, MIN_CLUSTER_SIDE));
        }
    }

    // 兜底检查：确保掩膜中不存在落在任何初始簇之外的像素（例如 RLE 超出归一化 bbox 边界）
    let (wu, hu) = (w as usize, h as usize);
    let mut stray: Option<PixelRect> = None;
    for y in 0..hu {
        let row = &effective_mask.data[y * wu..(y + 1) * wu];
        if !row.iter().any(|&v| v > 127) {
            continue;
        }
        let yu = y as u32;
        for (x, &v) in row.iter().enumerate() {
            if v > 127 {
                let xu = x as u32;
                if !rects.iter().any(|rc| rc.contains_point(xu, yu)) {
                    let pt = PixelRect {
                        x0: xu.saturating_sub(pad),
                        y0: yu.saturating_sub(pad),
                        x1: xu.saturating_add(1 + pad).min(w),
                        y1: yu.saturating_add(1 + pad).min(h),
                    };
                    stray = Some(match stray {
                        Some(cur) => cur.union(pt),
                        None => pt,
                    });
                }
            }
        }
    }
    if let Some(s) = stray {
        rects.push(expand_to_min_side(s, w, h, MIN_CLUSTER_SIDE));
    }
    if rects.is_empty() {
        return None;
    }

    // 迭代合并相交或间距 <= MERGE_GAP_PX 的簇，避免重复推理重叠上下文
    let mut changed = true;
    while changed {
        changed = false;
        let mut merged: Vec<PixelRect> = Vec::with_capacity(rects.len());
        for rc in rects {
            if let Some(existing) = merged.iter_mut().find(|m| m.intersects_with_gap(rc, MERGE_GAP_PX)) {
                *existing = existing.union(rc);
                changed = true;
            } else {
                merged.push(rc);
            }
        }
        rects = merged;
    }

    // 若任何簇内实际上没有任何掩膜像素则剔除
    rects.retain(|rc| {
        for y in rc.y0..rc.y1 {
            let row_off = y as usize * wu;
            if effective_mask.data[row_off + rc.x0 as usize..row_off + rc.x1 as usize]
                .iter()
                .any(|&v| v > 127)
            {
                return true;
            }
        }
        false
    });
    if rects.is_empty() {
        return None;
    }

    let full_area = (w as u64) * (h as u64);
    let cluster_area: u64 = rects.iter().map(|r| r.area()).sum();
    if cluster_area.saturating_mul(100) >= full_area.saturating_mul(MAX_CLUSTER_AREA_RATIO_PCT) {
        return None;
    }
    rects.sort_by_key(|r| (r.y0, r.x0));
    Some(rects)
}

/// 逐簇裁剪推理并仅将 effective_mask > 127 像素回写到 base_rgb（掩膜外 0 改动）
pub(crate) fn inpaint_by_clusters(
    base_rgb: &mut ImageBuffer,
    raw_rgb: &ImageBuffer,
    effective_mask: &MaskBuffer,
    clusters: &[PixelRect],
    inpainter: &dyn InpaintEngine,
) -> AppResult<()> {
    let w = raw_rgb.width as usize;
    for &rc in clusters {
        let (cw, ch) = (rc.width(), rc.height());
        if cw == 0 || ch == 0 {
            continue;
        }
        let (cwu, chu) = (cw as usize, ch as usize);
        let mut crop_rgb = vec![0u8; cwu * chu * 3];
        let mut crop_mask = vec![0u8; cwu * chu];
        for dy in 0..chu {
            let py = rc.y0 as usize + dy;
            let page_row = py * w + rc.x0 as usize;
            let local_row = dy * cwu;
            for dx in 0..cwu {
                let pi = page_row + dx;
                let li = local_row + dx;
                let is_mask = effective_mask.data[pi] > 127;
                let src = if is_mask { &raw_rgb.rgb } else { &base_rgb.rgb };
                crop_rgb[li * 3..li * 3 + 3].copy_from_slice(&src[pi * 3..pi * 3 + 3]);
                crop_mask[li] = if is_mask { 255 } else { 0 };
            }
        }

        let repaired = inpainter.inpaint(
            &ImageBuffer { width: cw, height: ch, rgb: crop_rgb },
            &MaskBuffer { width: cw, height: ch, data: crop_mask.clone() },
        )?;
        let expected_len = cwu * chu * 3;
        if repaired.width != cw || repaired.height != ch || repaired.rgb.len() != expected_len {
            return Err(AppError::Validation(format!(
                "分簇擦除引擎输出尺寸 ({}x{}) 与裁剪区 ({cw}x{ch}) 不一致",
                repaired.width, repaired.height
            )));
        }
        for dy in 0..chu {
            let py = rc.y0 as usize + dy;
            let page_row = py * w + rc.x0 as usize;
            let local_row = dy * cwu;
            for dx in 0..cwu {
                let li = local_row + dx;
                if crop_mask[li] > 127 {
                    let pi = page_row + dx;
                    base_rgb.rgb[pi * 3..pi * 3 + 3].copy_from_slice(&repaired.rgb[li * 3..li * 3 + 3]);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_region(x: f64, y: f64, w: f64, h: f64) -> RegionItem {
        RegionItem {
            id: "r".into(), page_id: "p".into(), sort_order: 0, panel_index: None,
            bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h, polygon_json: None,
            in_bubble: true, is_sfx: false, source_text: String::new(), translated_text: String::new(),
            font_family: None, font_size: None, writing_mode: "horizontal".into(),
            text_color: "#000".into(), stroke_color: None, bg_color: None,
            stroke_width: 0.0, rotation: 0.0, line_height: 1.2, letter_spacing: 0.0,
            text_align: "center".into(), style_json: "{}".into(), inpaint_mode: "lama".into(),
            translation_locked: false, inpaint_locked: false, region_locked: false,
            manual_edited: false, updated_at: String::new(),
        }
    }

    #[test]
    fn clusters_merge_nearby_and_skip_blank_webtoon_space() {
        let (w, h) = (1080u32, 4000u32);
        let mut data = vec![0u8; (w * h) as usize];
        // 顶部两相邻框 + 底部一远框
        let r1 = mk_region(0.1, 0.05, 0.2, 0.03);
        let r2 = mk_region(0.32, 0.06, 0.2, 0.03);
        let r3 = mk_region(0.4, 0.85, 0.2, 0.03);
        for (px, py) in [(200usize, 240usize), (420, 280), (500, 3450)] {
            data[py * w as usize + px] = 255;
        }
        let mask = MaskBuffer { width: w, height: h, data };
        let clusters = plan_inpaint_clusters(w, h, &mask, &[&r1, &r2, &r3], 12).expect("应生成分簇");
        assert_eq!(clusters.len(), 2, "顶部两近框应合并，底部远框独立成簇");
        let area: u64 = clusters.iter().map(|c| c.area()).sum();
        assert!(area < (w as u64 * h as u64) / 2, "分簇面积应远小于整张长图");
    }
}
