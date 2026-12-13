use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};
use uuid::Uuid;

use crate::db::models_pipeline::RegionItem;
use crate::db::pool::DbManager;
use crate::db::typeset_defaults::read_typeset_defaults;
pub use crate::db::repo_page_status::{
    commit_page_translation, mark_page_failed, mark_partial_ocr_failure, update_page_branch_results, update_page_clean_path_only,
    update_page_inpaint_done, update_page_inpaint_result, update_page_mid_status,
    update_page_translate_result, BranchState,
};
use crate::error::AppResult;

#[derive(Debug, Clone)]
pub struct DetectedRegionInsert {
    pub sort_order: i64,
    pub panel_index: Option<i64>,
    pub bbox_x: f64,
    pub bbox_y: f64,
    pub bbox_w: f64,
    pub bbox_h: f64,
    pub polygon_json: Option<String>,
    pub in_bubble: bool,
    pub is_sfx: bool,
    pub writing_mode: String,
}

pub(crate) fn map_region(row: &Row<'_>) -> rusqlite::Result<RegionItem> {
    Ok(RegionItem {
        id: row.get(0)?,
        page_id: row.get(1)?,
        sort_order: row.get(2)?,
        panel_index: row.get(3)?,
        bbox_x: row.get(4)?,
        bbox_y: row.get(5)?,
        bbox_w: row.get(6)?,
        bbox_h: row.get(7)?,
        polygon_json: row.get(8)?,
        in_bubble: row.get::<_, i64>(9)? != 0,
        is_sfx: row.get::<_, i64>(10)? != 0,
        source_text: row.get(11)?,
        translated_text: row.get(12)?,
        font_family: row.get(13)?,
        font_size: row.get(14)?,
        writing_mode: row.get(15)?,
        text_color: row.get(16)?,
        stroke_color: row.get(17)?,
        bg_color: row.get(18)?,
        stroke_width: row.get(19)?,
        rotation: row.get(20)?,
        line_height: row.get(21)?,
        letter_spacing: row.get(22)?,
        text_align: row.get(23)?,
        style_json: row.get(24)?,
        inpaint_mode: row.get(25)?,
        translation_locked: row.get::<_, i64>(26)? != 0,
        inpaint_locked: row.get::<_, i64>(27)? != 0,
        region_locked: row.get::<_, i64>(28)? != 0,
        manual_edited: row.get::<_, i64>(29)? != 0,
        updated_at: row.get(30)?,
    })
}

pub fn list_page_regions(db: &DbManager, page_id: &str) -> AppResult<Vec<RegionItem>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h,
                    polygon_json, in_bubble, is_sfx, source_text, translated_text, font_family,
                    font_size, writing_mode, text_color, stroke_color, bg_color, stroke_width,
                    rotation, line_height, letter_spacing, text_align, style_json, inpaint_mode,
                    translation_locked, inpaint_locked, region_locked, manual_edited, updated_at
             FROM regions WHERE page_id = ?1 ORDER BY sort_order ASC",
        )?;
        let rows = stmt.query_map(params![page_id], map_region)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    })
}

pub fn get_region(db: &DbManager, region_id: &str) -> AppResult<Option<RegionItem>> {
    db.read(|conn| {
        Ok(conn
            .query_row(
                "SELECT id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h,
                        polygon_json, in_bubble, is_sfx, source_text, translated_text, font_family,
                        font_size, writing_mode, text_color, stroke_color, bg_color, stroke_width,
                        rotation, line_height, letter_spacing, text_align, style_json, inpaint_mode,
                        translation_locked, inpaint_locked, region_locked, manual_edited, updated_at
                 FROM regions WHERE id = ?1",
                params![region_id],
                map_region,
            )
            .optional()?)
    })
}

fn bbox_iou_f64(a: [f64; 4], b: [f64; 4]) -> f64 {
    let ix1 = a[0].max(b[0]);
    let iy1 = a[1].max(b[1]);
    let ix2 = (a[0] + a[2]).min(b[0] + b[2]);
    let iy2 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    let union = (a[2] * a[3]).max(0.0) + (b[2] * b[3]).max(0.0) - inter;
    if union <= 1e-9 { 0.0 } else { inter / union }
}

/// 替换未锁定的检测框，严格保留锁定/手改框并按 IoU 去重防止重跑叠框
pub fn replace_unlocked_regions(
    db: &DbManager,
    page_id: String,
    items: Vec<DetectedRegionInsert>,
) -> AppResult<Vec<RegionItem>> {
    let pid = page_id.clone();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM regions WHERE page_id = ?1 AND region_locked = 0 AND manual_edited = 0
             AND translation_locked = 0 AND inpaint_locked = 0",
            params![page_id],
        )?;
        let mut locked_stmt = tx.prepare("SELECT bbox_x, bbox_y, bbox_w, bbox_h FROM regions WHERE page_id = ?1")?;
        let locked_boxes: Vec<[f64; 4]> = locked_stmt
            .query_map(params![page_id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?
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
                                  stroke_color, stroke_width, line_height, text_align, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        )?;
        for item in items {
            let cur_box = [item.bbox_x, item.bbox_y, item.bbox_w, item.bbox_h];
            if locked_boxes.iter().any(|lb| bbox_iou_f64(*lb, cur_box) >= 0.50) {
                continue;
            }
            let rid = Uuid::new_v4().to_string();
            stmt.execute(params![
                rid, page_id, base_order + item.sort_order, item.panel_index,
                item.bbox_x, item.bbox_y, item.bbox_w, item.bbox_h, item.polygon_json,
                i64::from(item.in_bubble), i64::from(item.is_sfx), defaults.font_family, item.writing_mode,
                defaults.stroke_color, defaults.stroke_width, defaults.line_height, defaults.text_align, now
            ])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}

/// OCR 写回原文时顺带清理流水线标志：`ocr_failed` 一律清除。手工框已有译文、不会再进入翻译，
/// 其 `translation_pending` 也一并清除，否则会永久残留并让该页反复被重试选中
const OCR_STYLE_JSON: &str = "CASE WHEN manual_edited = 1 AND trim(translated_text) <> '' THEN json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.ocr_failed', '$.translation_pending') ELSE json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.ocr_failed') END";
const OCR_WRITE_HEAD: &str = "UPDATE regions
     SET source_text = ?1,
         text_color = CASE WHEN manual_edited = 1 THEN text_color ELSE ?2 END,
         stroke_color = CASE WHEN manual_edited = 1 THEN stroke_color ELSE COALESCE(?3, stroke_color) END,
         bg_color = CASE WHEN manual_edited = 1 THEN bg_color ELSE ?4 END,
         font_size = CASE WHEN manual_edited = 1 THEN font_size ELSE ?5 END,
         writing_mode = CASE WHEN manual_edited = 1 THEN writing_mode ELSE ?6 END,
         style_json = ";
const OCR_WRITE_TAIL: &str = ",
         updated_at = ?7
     WHERE id = ?8 AND region_locked = 0 AND translation_locked = 0 AND (manual_edited = 0 OR trim(source_text) = '')";
/// 组装 OCR 写回语句：三段都是本文件内的常量，不包含任何外部输入
fn ocr_write_sql() -> String {
    format!("{OCR_WRITE_HEAD}CASE WHEN source_text = ?1 THEN {OCR_STYLE_JSON} ELSE json_remove({OCR_STYLE_JSON}, '$.review_status', '$.review_hash') END{OCR_WRITE_TAIL}")
}

pub fn update_region_ocr_color(
    db: &DbManager,
    region_id: String,
    source_text: String,
    text_color: String,
    stroke_color: Option<String>,
    bg_color: Option<String>,
    font_size: f64,
    writing_mode: String,
) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        conn.execute(&ocr_write_sql(), params![
                source_text,
                text_color,
                stroke_color,
                bg_color,
                font_size,
                writing_mode,
                now,
                region_id
            ])?;
        Ok(())
    })
}

/// 批量写回一页内所有 OCR 与颜色样式（单事务提交）
pub fn batch_update_region_ocr_color(
    db: &DbManager,
    items: Vec<(String, String, String, Option<String>, Option<String>, f64, String)>,
) -> AppResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(&ocr_write_sql())?;
            for (rid, src, tc, sc, bg, fs, wm) in items {
                stmt.execute(params![src, tc, sc, bg, fs, wm, now, rid])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

/// 写回译文：SQL 层强制跳过 translation_locked = 1；仅单框强制重译 (force=true) 可覆写 manual_edited = 1
pub fn update_region_translation(
    db: &DbManager,
    region_id: String,
    translated_text: String,
    force: bool,
) -> AppResult<()> {
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let sql = if force {
            "UPDATE regions SET translated_text = ?1,
             style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.translation_pending', '$.review_status', '$.review_hash'),
             updated_at = ?2 WHERE id = ?3 AND translation_locked = 0"
        } else {
            "UPDATE regions SET translated_text = ?1,
             style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.translation_pending', '$.review_status', '$.review_hash'),
             updated_at = ?2 WHERE id = ?3 AND translation_locked = 0 AND (manual_edited = 0 OR trim(translated_text) = '')"
        };
        conn.execute(sql, params![translated_text, now, region_id])?;
        Ok(())
    })
}

/// 单事务批量写回一页译文（严格保护 translation_locked 与 manual_edited）
pub fn batch_update_region_translations(
    db: &DbManager,
    items: Vec<(String, String)>,
    force: bool,
) -> AppResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let sql = if force {
            "UPDATE regions SET translated_text = ?1,
             style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.translation_pending', '$.review_status', '$.review_hash'),
             updated_at = ?2 WHERE id = ?3 AND translation_locked = 0"
        } else {
            "UPDATE regions SET translated_text = ?1,
             style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.translation_pending', '$.review_status', '$.review_hash'),
             updated_at = ?2 WHERE id = ?3 AND translation_locked = 0 AND (manual_edited = 0 OR trim(translated_text) = '')"
        };
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(sql)?;
            for (rid, txt) in items {
                stmt.execute(params![txt, now, rid])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}
