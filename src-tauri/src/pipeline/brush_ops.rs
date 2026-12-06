use std::fs;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::db::models::PageItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::inpaint_crop::save_clean_png_atomic;
use crate::pipeline::mask_utils::decode_rgb_image;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BrushStrokePoint {
    pub x: f32,
    pub y: f32,
}

fn dist_sq_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return (px - ax).powi(2) + (py - ay).powi(2);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = ax + t * dx;
    let proj_y = ay + t * dy;
    (px - proj_x).powi(2) + (py - proj_y).powi(2)
}

/// 还原笔刷同步实现：若缺擦除底图先以原图初始化，再按点列胶囊轨迹把原图像素拷贝回底图
pub fn restore_clean_brush_sync(
    db: &DbManager,
    page_id: &str,
    strokes: &[BrushStrokePoint],
    radius_norm: f32,
) -> AppResult<PageItem> {
    if strokes.is_empty() {
        return Err(AppError::Validation("还原笔刷轨迹不能为空".to_string()));
    }
    if strokes.len() > 20_000 {
        return Err(AppError::Validation("单次笔刷轨迹点数超出上限（最多 20000 点）".to_string()));
    }
    if !radius_norm.is_finite() || radius_norm <= 0.0 {
        return Err(AppError::Validation("笔刷半径必须为大于 0 的有限数值".to_string()));
    }
    for pt in strokes {
        if !pt.x.is_finite() || !pt.y.is_finite() {
            return Err(AppError::Validation("笔刷坐标包含非法数值".to_string()));
        }
    }

    let (book_id, existing_clean, locked): (String, Option<String>, bool) = db.read(|conn| {
        conn.query_row(
            "SELECT book_id, clean_image_path, page_locked FROM pages WHERE id = ?1 AND is_trashed = 0",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("页面不存在: {page_id}")))
    })?;
    if locked {
        return Err(AppError::Validation("当前页面已整页锁定，无法使用还原笔刷".to_string()));
    }

    let raw_rgb = decode_rgb_image(&read_page_raw(db, page_id)?.bytes)?;
    let (w, h) = (raw_rgb.width, raw_rgb.height);
    if w == 0 || h == 0 {
        return Err(AppError::Validation("原图尺寸无效".to_string()));
    }

    let mut clean_rgb = existing_clean
        .as_deref()
        .and_then(|rel| db.paths().resolve_clean_image(rel))
        .filter(|abs| abs.is_file())
        .and_then(|abs| fs::read(abs).ok())
        .and_then(|bytes| decode_rgb_image(&bytes).ok())
        .filter(|img| img.width == w && img.height == h)
        .unwrap_or_else(|| raw_rgb.clone());

    let r_px = (radius_norm.clamp(0.001, 0.25) * w.max(h) as f32).max(1.0);
    let r_sq = r_px * r_px;
    let r_ceil = r_px.ceil() as i32 + 1;
    let wf = w as f32;
    let hf = h as f32;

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
                    let off = ((y * w + x) * 3) as usize;
                    clean_rgb.rgb[off..off + 3].copy_from_slice(&raw_rgb.rgb[off..off + 3]);
                }
            }
        }
    }

    save_clean_png_atomic(db, &book_id, page_id, &clean_rgb)?;
    let clean_rel = format!("cache/clean/{book_id}/{page_id}.png");
    let pid_w = page_id.to_string();
    let paths = db.paths().clone();
    db.write(move |conn| {
        let tx = conn.transaction()?;
        let cur_locked: i64 = tx
            .query_row("SELECT page_locked FROM pages WHERE id = ?1", params![pid_w], |r| r.get(0))
            .optional()?
            .ok_or_else(|| AppError::NotFound(format!("页面不存在: {pid_w}")))?;
        if cur_locked != 0 {
            return Err(AppError::Validation("当前页面已整页锁定，已中止写入还原底图".to_string()));
        }
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "UPDATE pages SET clean_image_path = ?1, updated_at = ?2 WHERE id = ?3",
            params![clean_rel, now, pid_w],
        )?;
        let item = tx.query_row(
            "SELECT id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip,
                    status, translate_status, inpaint_status, error_stage, error_message,
                    page_locked, is_trashed, clean_image_path, updated_at
             FROM pages WHERE id = ?1",
            params![pid_w],
            |row| {
                let clean: Option<String> = row.get(15)?;
                let missing = clean
                    .as_deref()
                    .is_some_and(|r| !paths.resolve_clean_image(r).is_some_and(|a| a.is_file()));
                Ok(PageItem {
                    id: row.get(0)?,
                    book_id: row.get(1)?,
                    chapter_id: row.get(2)?,
                    page_index: row.get(3)?,
                    rel_path: row.get(4)?,
                    width: row.get(5)?,
                    height: row.get(6)?,
                    is_webtoon_strip: row.get::<_, i64>(7)? != 0,
                    status: row.get(8)?,
                    translate_status: row.get(9)?,
                    inpaint_status: row.get(10)?,
                    error_stage: row.get(11)?,
                    error_message: row.get(12)?,
                    page_locked: row.get::<_, i64>(13)? != 0,
                    is_trashed: row.get::<_, i64>(14)? != 0,
                    clean_image_path: clean,
                    clean_file_missing: missing,
                    updated_at: row.get(16)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(item)
    })
}
