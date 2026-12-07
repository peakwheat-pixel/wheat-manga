//! 涂抹重擦（Inpaint Brush）后端同步执行逻辑：局部 128px 上下文裁切 + Candle LaMa 重绘并避开锁定气泡

use std::sync::Arc;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::db::models::PageItem;
use crate::db::repo_regions::list_page_regions;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::pipeline::brush_ops::{
    commit_brush_clean_page, dist_sq_to_segment, load_brush_base_buffers, query_page_item,
    BrushStrokePoint,
};
use crate::pipeline::mask_utils::build_region_mask;
use crate::pipeline::region_ops::resolve_active_models;

/// 涂抹重擦同步实现：对用户笔刷涂抹胶囊区域做局部 128px 邻域 LaMa 擦除，自动扣除 inpaint_locked 保护区
pub fn inpaint_clean_brush_sync(
    db: &DbManager,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    page_id: &str,
    strokes: &[BrushStrokePoint],
    radius_norm: f32,
) -> AppResult<PageItem> {
    let all_regions = list_page_regions(db, page_id)?;
    let has_locked = all_regions.iter().any(|r| r.inpaint_locked);
    let (book_id, raw_rgb, mut clean_rgb) = load_brush_base_buffers(db, page_id, strokes, radius_norm, "涂抹重擦", has_locked)?;
    let (w, h) = (raw_rgb.width, raw_rgb.height);
    let r_px = (radius_norm.clamp(0.001, 0.25) * w.max(h) as f32).max(1.0);
    let r_sq = r_px * r_px;
    let r_ceil = r_px.ceil() as i32 + 1;
    let (wf, hf) = (w as f32, h as f32);

    let locked_bounds: Vec<_> = all_regions
        .iter()
        .filter(|r| r.inpaint_locked)
        .map(|r| {
            let mut s = r.clone();
            s.polygon_json = None;
            s
        })
        .collect();
    let locked_mask = (!locked_bounds.is_empty()).then(|| {
        let refs: Vec<_> = locked_bounds.iter().collect();
        build_region_mask(w, h, &refs, None, 5)
    });

    let mut page_stroke = vec![0u8; (w * h) as usize];
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    let mut has_fg = false;
    let to_px = |p: &BrushStrokePoint| (p.x.clamp(0.0, 1.0) * wf, p.y.clamp(0.0, 1.0) * hf);
    let seg_count = if strokes.len() == 1 { 1 } else { strokes.len() - 1 };
    for idx in 0..seg_count {
        let (ax, ay) = to_px(&strokes[idx]);
        let (bx, by) = if strokes.len() == 1 { (ax, ay) } else { to_px(&strokes[idx + 1]) };
        let x0 = (ax.min(bx).floor() as i32 - r_ceil).max(0) as u32;
        let y0 = (ay.min(by).floor() as i32 - r_ceil).max(0) as u32;
        let x1 = (ax.max(bx).ceil() as i32 + r_ceil).min(w as i32 - 1).max(0) as u32;
        let y1 = (ay.max(by).ceil() as i32 + r_ceil).min(h as i32 - 1).max(0) as u32;
        for y in y0..=y1 {
            let py = y as f32 + 0.5;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                if dist_sq_to_segment(px, py, ax, ay, bx, by) <= r_sq {
                    let p_idx = (y * w + x) as usize;
                    if locked_mask.as_ref().is_none_or(|lm| lm.data[p_idx] == 0) {
                        page_stroke[p_idx] = 255;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                        has_fg = true;
                    }
                }
            }
        }
    }

    if !has_fg {
        return query_page_item(db, page_id);
    }

    let pad = 128u32;
    let cx0 = min_x.saturating_sub(pad);
    let cy0 = min_y.saturating_sub(pad);
    let cx1 = (max_x + 1 + pad).min(w);
    let cy1 = (max_y + 1 + pad).min(h);
    let cw = cx1.saturating_sub(cx0).max(16).min(w.saturating_sub(cx0));
    let ch = cy1.saturating_sub(cy0).max(16).min(h.saturating_sub(cy0));
    let mut crop_rgb = vec![0u8; (cw * ch * 3) as usize];
    let mut crop_mask = vec![0u8; (cw * ch) as usize];
    for dy in 0..ch {
        for dx in 0..cw {
            let p_idx = ((cy0 + dy) * w + (cx0 + dx)) as usize;
            let l_idx = (dy * cw + dx) as usize;
            crop_rgb[l_idx * 3..l_idx * 3 + 3].copy_from_slice(&clean_rgb.rgb[p_idx * 3..p_idx * 3 + 3]);
            crop_mask[l_idx] = page_stroke[p_idx];
        }
    }
    let (_, _, act_inp) = resolve_active_models(db);
    let inpainter = hub.get_local_lama_inpainter(registry, act_inp.as_deref())?;
    let repaired = inpainter.inpaint(
        &ImageBuffer { width: cw, height: ch, rgb: crop_rgb },
        &MaskBuffer { width: cw, height: ch, data: crop_mask.clone() },
    )?;
    let expected_len = (cw as usize) * (ch as usize) * 3;
    if repaired.width != cw || repaired.height != ch || repaired.rgb.len() != expected_len {
        return Err(AppError::Validation(format!(
            "涂抹擦除引擎输出尺寸 ({}x{}) 与裁剪区 ({cw}x{ch}) 不一致",
            repaired.width, repaired.height
        )));
    }
    for dy in 0..ch {
        for dx in 0..cw {
            let l_idx = (dy * cw + dx) as usize;
            if crop_mask[l_idx] > 127 {
                let p_idx = ((cy0 + dy) * w + (cx0 + dx)) as usize;
                clean_rgb.rgb[p_idx * 3..p_idx * 3 + 3].copy_from_slice(&repaired.rgb[l_idx * 3..l_idx * 3 + 3]);
            }
        }
    }
    hub.touch_activity();

    commit_brush_clean_page(db, &book_id, page_id, &clean_rgb, "当前页面已整页锁定，已中止写入涂抹擦除底图")
}
