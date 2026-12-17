use std::collections::HashMap;

use chrono::Utc;
use rusqlite::params;
use uuid::Uuid;

use crate::ai::traits::DetectedRegion;
use crate::db::models_pipeline::RegionItem;
use crate::db::pool::DbManager;
use crate::db::repo_page_status::{derive_branch_outcome, BranchState};
use crate::db::repo_regions::{list_page_regions, DetectedRegionInsert};
use crate::db::typeset_defaults::read_typeset_defaults;
use crate::error::AppResult;

fn bbox_iou_f64(a: [f64; 4], b: [f64; 4]) -> f64 {
    let ix1 = a[0].max(b[0]);
    let iy1 = a[1].max(b[1]);
    let ix2 = (a[0] + a[2]).min(b[0] + b[2]);
    let iy2 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    let union = (a[2] * a[3]).max(0.0) + (b[2] * b[3]).max(0.0) - inter;
    if union <= 1e-9 { 0.0 } else { inter / union }
}

/// 单事务落盘检测阶段：替换未锁定区域（内联写入 mask_rle 与 inpaint_pending）、刷新页面为 detected
pub fn commit_detect_stage(
    db: &DbManager,
    page_id: String,
    detected: &[DetectedRegion],
    inserts: Vec<DetectedRegionInsert>,
    sfx_skip: bool,
) -> AppResult<(Vec<RegionItem>, HashMap<String, Vec<u8>>)> {
    let pid = page_id.clone();
    let rle_by_idx: Vec<Option<Vec<u8>>> = detected.iter().map(|d| d.mask_rle.clone()).collect();
    let mut rle_map = HashMap::new();
    let inserted_rles: Vec<(String, Vec<u8>)> = db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM regions WHERE page_id = ?1 AND region_locked = 0 AND manual_edited = 0
             AND translation_locked = 0 AND inpaint_locked = 0",
            params![page_id],
        )?;
        let mut locked_stmt = tx.prepare("SELECT id, bbox_x, bbox_y, bbox_w, bbox_h, inpaint_locked, is_sfx FROM regions WHERE page_id = ?1")?;
        let kept_rows: Vec<(String, [f64; 4], bool, bool)> = locked_stmt
            .query_map(params![page_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?],
                    r.get::<_, i64>(5)? != 0,
                    r.get::<_, i64>(6)? != 0,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(locked_stmt);

        let base_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM regions WHERE page_id = ?1",
            params![page_id],
            |r| r.get(0),
        )?;
        let defaults = read_typeset_defaults(&tx);
        let mut stmt = tx.prepare(
            "INSERT INTO regions (id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h,
                                  polygon_json, in_bubble, is_sfx, font_family, writing_mode,
                                  stroke_color, stroke_width, line_height, text_align, style_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        )?;
        let mut out_rles = Vec::new();
        for (idx, item) in inserts.into_iter().enumerate() {
            let cur_box = [item.bbox_x, item.bbox_y, item.bbox_w, item.bbox_h];
            if kept_rows.iter().any(|(_, lb, _, _)| bbox_iou_f64(*lb, cur_box) >= 0.50) {
                continue;
            }
            let rid = Uuid::new_v4().to_string();
            let mut style_obj = serde_json::Map::new();
            if !(sfx_skip && item.is_sfx) {
                style_obj.insert("inpaint_pending".into(), serde_json::Value::Bool(true));
            }
            if let Some(rle) = rle_by_idx.get(idx).and_then(|v| v.as_ref()) {
                if let Ok(rle_str) = std::str::from_utf8(rle) {
                    style_obj.insert("mask_rle".into(), serde_json::Value::String(rle_str.to_string()));
                }
                out_rles.push((rid.clone(), rle.clone()));
            }
            let style_json = serde_json::Value::Object(style_obj).to_string();
            stmt.execute(params![
                rid, page_id, base_order + item.sort_order, item.panel_index,
                item.bbox_x, item.bbox_y, item.bbox_w, item.bbox_h, item.polygon_json,
                i64::from(item.in_bubble), i64::from(item.is_sfx), defaults.font_family, item.writing_mode,
                defaults.stroke_color, defaults.stroke_width, defaults.line_height, defaults.text_align,
                style_json, now
            ])?;
        }
        drop(stmt);

        let kept_pending_ids: Vec<&str> = kept_rows
            .iter()
            .filter(|(_, _, inp_locked, is_sfx)| !*inp_locked && !(sfx_skip && *is_sfx))
            .map(|(id, _, _, _)| id.as_str())
            .collect();
        if !kept_pending_ids.is_empty() {
            let mut u_stmt = tx.prepare(
                "UPDATE regions SET style_json = json_set(CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END, '$.inpaint_pending', json('true')) WHERE id = ?1",
            )?;
            for id in kept_pending_ids {
                u_stmt.execute(params![id])?;
            }
        }

        tx.execute(
            "UPDATE pages
             SET status = 'detected', translate_status = 'pending', inpaint_status = 'pending',
                 error_stage = NULL, error_message = NULL, updated_at = ?1
             WHERE id = ?2",
            params![now, page_id],
        )?;
        tx.commit()?;
        Ok(out_rles)
    })?;
    for (rid, rle) in inserted_rles {
        rle_map.insert(rid, rle);
    }
    let saved = list_page_regions(db, &pid)?;
    Ok((saved, rle_map))
}

/// 单事务落盘 OCR + 颜色样式与失败标记，并可选推进页状态至 ocr_done
pub fn commit_ocr_color_stage(
    db: &DbManager,
    page_id: String,
    updates: Vec<(String, String, String, Option<String>, Option<String>, f64, String)>,
    failed_ids: Vec<String>,
    preserve_inpaint_status: bool,
) -> AppResult<Vec<RegionItem>> {
    let pid = page_id.clone();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        if !updates.is_empty() {
            let base_json = "CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END";
            let style_ok = format!(
                "CASE WHEN manual_edited = 1 AND trim(translated_text) <> '' \
                 THEN json_remove({base_json}, '$.ocr_failed', '$.translation_pending') \
                 ELSE json_set(json_remove({base_json}, '$.ocr_failed'), '$.translation_pending', json('true')) END"
            );
            let sql = format!(
                "UPDATE regions
                 SET source_text = ?1,
                     text_color = CASE WHEN manual_edited = 1 THEN text_color ELSE ?2 END,
                     stroke_color = CASE WHEN manual_edited = 1 THEN stroke_color ELSE COALESCE(?3, stroke_color) END,
                     bg_color = CASE WHEN manual_edited = 1 THEN bg_color ELSE ?4 END,
                     font_size = CASE WHEN manual_edited = 1 THEN font_size ELSE ?5 END,
                     writing_mode = CASE WHEN manual_edited = 1 THEN writing_mode ELSE ?6 END,
                     style_json = CASE WHEN source_text = ?1 THEN {style_ok} ELSE json_remove({style_ok}, '$.review_status', '$.review_hash') END,
                     updated_at = ?7
                 WHERE id = ?8 AND region_locked = 0 AND translation_locked = 0 AND (manual_edited = 0 OR trim(source_text) = '')"
            );
            let mut stmt = tx.prepare(&sql)?;
            for (rid, src, tc, sc, bg, fs, wm) in updates {
                stmt.execute(params![src, tc, sc, bg, fs, wm, now, rid])?;
            }
        }
        if !failed_ids.is_empty() {
            let mut f_stmt = tx.prepare(
                "UPDATE regions SET style_json = json_set(CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END, '$.ocr_failed', json('true'), '$.translation_pending', json('true')) WHERE id = ?1",
            )?;
            for rid in failed_ids {
                f_stmt.execute(params![rid])?;
            }
        }
        if !preserve_inpaint_status {
            tx.execute(
                "UPDATE pages
                 SET status = 'ocr_done', translate_status = 'pending', inpaint_status = 'pending',
                     error_stage = NULL, error_message = NULL, updated_at = ?1
                 WHERE id = ?2",
                params![now, page_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}

/// 单事务清除 inpaint_pending 并更新页面擦除成功状态与底图路径
pub fn commit_inpaint_done_stage(
    db: &DbManager,
    page_id: String,
    painting_ids: Vec<String>,
    clean_rel: String,
) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        if !painting_ids.is_empty() {
            let mut stmt = tx.prepare(
                "UPDATE regions SET style_json = json_remove(CASE WHEN json_valid(style_json) AND json_type(style_json)='object' THEN style_json ELSE '{}' END, '$.inpaint_pending') WHERE id = ?1",
            )?;
            for id in painting_ids {
                stmt.execute(params![id])?;
            }
        }
        let (tr_status, old_err): (String, Option<String>) = tx.query_row(
            "SELECT translate_status, error_message FROM pages WHERE id = ?1",
            params![page_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let inp_str = BranchState::Done.as_str();
        let (final_status, err_stage) = derive_branch_outcome(&tr_status, inp_str);
        let merged_err = if tr_status == "failed" { old_err } else { None };
        tx.execute(
            "UPDATE pages
             SET status = ?1, inpaint_status = ?2, clean_image_path = ?3,
                 error_stage = ?4, error_message = ?5, updated_at = ?6
             WHERE id = ?7",
            params![final_status, inp_str, clean_rel, err_stage, merged_err, now, page_id],
        )?;
        tx.commit()?;
        Ok(())
    })
}
