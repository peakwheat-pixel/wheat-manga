use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::{CreateRegionInput, MergeRegionsInput, UpdateRegionInput};
use crate::db::pool::DbManager;
use crate::db::repo_regions::{get_region, list_page_regions};
use crate::db::typeset_defaults::read_typeset_defaults;
use crate::error::{AppError, AppResult};

pub(crate) fn ensure_page_unlocked(conn: &Connection, page_id: &str) -> AppResult<()> {
    let locked: Option<i64> = conn
        .query_row("SELECT page_locked FROM pages WHERE id = ?1", params![page_id], |r| r.get(0))
        .optional()?;
    match locked {
        None => Err(AppError::NotFound(format!("页面不存在: {page_id}"))),
        Some(1) => Err(AppError::Validation("当前页已整页锁定（page_locked），请先解锁后再编辑".to_string())),
        Some(_) => Ok(()),
    }
}

pub(crate) fn clamp_bbox(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let cx = if x.is_finite() { x.clamp(0.0, 0.995) } else { 0.0 };
    let cy = if y.is_finite() { y.clamp(0.0, 0.995) } else { 0.0 };
    let cw = if w.is_finite() { w.clamp(0.005, 1.0 - cx) } else { 0.05 };
    let ch = if h.is_finite() { h.clamp(0.005, 1.0 - cy) } else { 0.05 };
    (cx, cy, cw, ch)
}

pub(crate) fn validate_region_enums(writing_mode: &str, text_align: &str, inpaint_mode: &str) -> AppResult<()> {
    if !matches!(writing_mode, "vertical" | "horizontal") {
        return Err(AppError::Validation(format!("无效的排版方向: {writing_mode}")));
    }
    if !matches!(text_align, "start" | "center" | "end") {
        return Err(AppError::Validation(format!("无效的对齐方式: {text_align}")));
    }
    if !matches!(inpaint_mode, "lama" | "auto" | "solid_fill" | "custom") {
        return Err(AppError::Validation(format!("无效的擦除模式: {inpaint_mode}")));
    }
    Ok(())
}

pub(crate) fn sanitize_style_nums(lh: f64, ls: f64, sw: f64, rot: f64, fs: Option<f64>) -> (f64, f64, f64, f64, Option<f64>) {
    (
        if lh.is_finite() { lh.clamp(0.8, 3.0) } else { 1.25 },
        if ls.is_finite() { ls.clamp(-0.2, 1.0) } else { 0.0 },
        if sw.is_finite() { sw.clamp(0.0, 12.0) } else { 0.0 },
        if rot.is_finite() { rot.clamp(-180.0, 180.0) } else { 0.0 },
        fs.filter(|v| v.is_finite()).map(|v| v.clamp(6.0, 240.0)),
    )
}

pub fn create_region(db: &DbManager, input: CreateRegionInput) -> AppResult<RegionItem> {
    validate_region_enums(&input.writing_mode, "center", "lama")?;
    let (bx, by, bw, bh) = clamp_bbox(input.bbox_x, input.bbox_y, input.bbox_w, input.bbox_h);
    let rid = Uuid::new_v4().to_string();
    let rid_q = rid.clone();
    db.write(move |conn| {
        ensure_page_unlocked(conn, &input.page_id)?;
        let defaults = read_typeset_defaults(conn);
        let now = Utc::now().to_rfc3339();
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM regions WHERE page_id = ?1",
            params![input.page_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO regions (id, page_id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h,
                                  in_bubble, is_sfx, source_text, translated_text, font_family,
                                  writing_mode, text_color, stroke_color, stroke_width,
                                  line_height, text_align, inpaint_mode, manual_edited, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, '#000000', ?14, ?15, ?16, ?17, 'lama', 1, ?18)",
            params![
                rid, input.page_id, next_order, bx, by, bw, bh,
                i64::from(input.in_bubble), i64::from(input.is_sfx),
                input.source_text.unwrap_or_default(), input.translated_text.unwrap_or_default(),
                defaults.font_family, input.writing_mode, defaults.stroke_color, defaults.stroke_width,
                defaults.line_height, defaults.text_align, now
            ],
        )?;
        Ok(())
    })?;
    get_region(db, &rid_q)?.ok_or_else(|| AppError::NotFound("新建气泡查询失败".to_string()))
}

#[allow(clippy::type_complexity)]
pub fn update_region(db: &DbManager, input: UpdateRegionInput) -> AppResult<RegionItem> {
    validate_region_enums(&input.writing_mode, &input.text_align, &input.inpaint_mode)?;
    let (bx, by, bw, bh) = clamp_bbox(input.bbox_x, input.bbox_y, input.bbox_w, input.bbox_h);
    let (lh, ls, sw, rot, fs) = sanitize_style_nums(input.line_height, input.letter_spacing, input.stroke_width, input.rotation, input.font_size);
    let rid_q = input.id.clone();
    db.write(move |conn| {
        let cur = get_region_row_conn(conn, &input.id)?
            .ok_or_else(|| AppError::NotFound("目标气泡不存在".to_string()))?;
        ensure_page_unlocked(conn, &cur.page_id)?;
        let now = Utc::now().to_rfc3339();
        let font_fam = input.font_family.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let tc = if input.text_color.trim().is_empty() { "#000000".to_string() } else { input.text_color.trim().to_string() };
        let sc = input.stroke_color.filter(|s| !s.trim().is_empty());
        let bg = input.bg_color.filter(|s| !s.trim().is_empty());
        let f64_eq = |a: f64, b: f64| (a - b).abs() <= 1e-6;
        let opt_f64_eq = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-4,
            (None, None) => true,
            _ => false,
        };
        let bbox_changed = !f64_eq(cur.bbox_x, bx)
            || !f64_eq(cur.bbox_y, by)
            || !f64_eq(cur.bbox_w, bw)
            || !f64_eq(cur.bbox_h, bh);
        let content_or_style_changed = bbox_changed
            || cur.in_bubble != input.in_bubble
            || cur.is_sfx != input.is_sfx
            || cur.source_text != input.source_text
            || cur.translated_text != input.translated_text
            || cur.font_family != font_fam
            || !opt_f64_eq(cur.font_size, fs)
            || cur.writing_mode != input.writing_mode
            || cur.text_color != tc
            || cur.stroke_color != sc
            || cur.bg_color != bg
            || !f64_eq(cur.stroke_width, sw)
            || !f64_eq(cur.rotation, rot)
            || !f64_eq(cur.line_height, lh)
            || !f64_eq(cur.letter_spacing, ls)
            || cur.text_align != input.text_align
            || cur.inpaint_mode != input.inpaint_mode;
        let effective_manual = cur.manual_edited || input.manual_edited || content_or_style_changed;
        let mut style = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&cur.style_json).unwrap_or_default();
        // 首次进入精修后将使用局部块对齐，避免旧的重排元数据覆盖当前显示。
        if effective_manual && !cur.manual_edited {
            let align = read_typeset_defaults(conn).block_align;
            style.insert("block_align".into(), serde_json::json!(align));
        }
        if cur.source_text != input.source_text && !input.source_text.trim().is_empty() {
            style.remove("ocr_failed");
        }
        if cur.translated_text != input.translated_text && !input.translated_text.trim().is_empty() {
            style.remove("translation_pending");
        }
        if cur.translated_text != input.translated_text || cur.source_text != input.source_text {
            style.remove("review_status");
            style.remove("review_hash");
        }
        if bbox_changed {
            style.remove("mask_rle");
        }
        let next_polygon = if bbox_changed { None } else { cur.polygon_json };
        conn.execute(
            "UPDATE regions SET bbox_x=?1, bbox_y=?2, bbox_w=?3, bbox_h=?4, polygon_json=?5, in_bubble=?6, is_sfx=?7,
                source_text=?8, translated_text=?9, font_family=?10, font_size=?11, writing_mode=?12,
                text_color=?13, stroke_color=?14, bg_color=?15, stroke_width=?16, rotation=?17,
                line_height=?18, letter_spacing=?19, text_align=?20, inpaint_mode=?21,
                translation_locked=?22, inpaint_locked=?23, region_locked=?24, manual_edited=?25, updated_at=?26, style_json=?28
             WHERE id=?27",
            params![
                bx, by, bw, bh, next_polygon, i64::from(input.in_bubble), i64::from(input.is_sfx),
                input.source_text, input.translated_text, font_fam, fs, input.writing_mode,
                tc, sc, bg, sw, rot, lh, ls, input.text_align, input.inpaint_mode,
                i64::from(input.translation_locked), i64::from(input.inpaint_locked),
                i64::from(input.region_locked), i64::from(effective_manual), now, input.id, serde_json::Value::Object(style).to_string()
            ],
        )?;
        Ok(())
    })?;
    get_region(db, &rid_q)?.ok_or_else(|| AppError::NotFound("更新后气泡不存在".to_string()))
}

fn get_region_row_conn(conn: &Connection, region_id: &str) -> AppResult<Option<RegionItem>> {
    use crate::db::repo_regions::map_region;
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
}

pub fn delete_regions(db: &DbManager, page_id: String, region_ids: Vec<String>) -> AppResult<Vec<RegionItem>> {
    if region_ids.is_empty() {
        return list_page_regions(db, &page_id);
    }
    let pid = page_id.clone();
    db.write(move |conn| {
        ensure_page_unlocked(conn, &page_id)?;
        let tx = conn.transaction()?;
        for rid in &region_ids {
            let row: Option<(String, i64, i64, i64)> = tx
                .query_row("SELECT page_id, translation_locked, inpaint_locked, region_locked FROM regions WHERE id = ?1", params![rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .optional()?;
            let Some((r_pid, tl, il, rl)) = row else { continue };
            if r_pid != page_id {
                return Err(AppError::Validation("待删除气泡不属于当前页面".to_string()));
            }
            if tl != 0 || il != 0 || rl != 0 {
                return Err(AppError::Validation("选中的气泡包含已锁定项（译锁/擦锁/框锁），请先解锁再删除".to_string()));
            }
            tx.execute("DELETE FROM regions WHERE id = ?1 AND page_id = ?2", params![rid, page_id])?;
        }
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}

pub fn merge_regions(db: &DbManager, input: MergeRegionsInput) -> AppResult<Vec<RegionItem>> {
    let mut unique_ids = Vec::new();
    let mut seen = HashSet::new();
    for id in input.region_ids {
        if seen.insert(id.clone()) { unique_ids.push(id); }
    }
    if unique_ids.len() < 2 {
        return Err(AppError::Validation("请至少选择 2 个气泡再执行合并".to_string()));
    }
    let pid = input.page_id.clone();
    db.write(move |conn| {
        ensure_page_unlocked(conn, &input.page_id)?;
        let tx = conn.transaction()?;
        let all = {
            let mut stmt = tx.prepare("SELECT id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h, in_bubble, is_sfx, source_text, translated_text, translation_locked, inpaint_locked, region_locked, style_json FROM regions WHERE page_id = ?1 ORDER BY sort_order ASC")?;
            let rows = stmt.query_map(params![input.page_id], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, i64>(6)? != 0, r.get::<_, i64>(7)? != 0,
                r.get::<_, String>(8)?, r.get::<_, String>(9)?, r.get::<_, i64>(10)? != 0, r.get::<_, i64>(11)? != 0,
                r.get::<_, i64>(12)? != 0, r.get::<_, String>(13)?,
            )))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let targets: Vec<_> = all.into_iter().filter(|r| seen.contains(&r.0)).collect();
        if targets.len() != seen.len() {
            return Err(AppError::NotFound("部分待合并气泡不存在或不属于当前页面".to_string()));
        }
        if targets.iter().any(|r| r.10 || r.11 || r.12) {
            return Err(AppError::Validation("待合并气泡包含已锁定项，请先解锁再合并".to_string()));
        }
        let min_x = targets.iter().map(|r| r.2).fold(f64::INFINITY, f64::min);
        let min_y = targets.iter().map(|r| r.3).fold(f64::INFINITY, f64::min);
        let max_x2 = targets.iter().map(|r| r.2 + r.4).fold(0.0_f64, f64::max);
        let max_y2 = targets.iter().map(|r| r.3 + r.5).fold(0.0_f64, f64::max);
        let (bx, by, bw, bh) = clamp_bbox(min_x, min_y, max_x2 - min_x, max_y2 - min_y);
        let join_txt = |vals: Vec<&str>| vals.into_iter().map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        let merged_src = join_txt(targets.iter().map(|r| r.8.as_str()).collect());
        let merged_tr = join_txt(targets.iter().map(|r| r.9.as_str()).collect());
        let keep_id = &targets[0].0;
        let mut keep_style = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&targets[0].13).unwrap_or_default();
        if !merged_src.is_empty() { keep_style.remove("ocr_failed"); }
        keep_style.remove("review_status");
        keep_style.remove("review_hash");
        if !merged_tr.is_empty() { keep_style.remove("translation_pending"); }
        keep_style.remove("mask_rle");
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "UPDATE regions SET bbox_x=?1, bbox_y=?2, bbox_w=?3, bbox_h=?4, polygon_json=NULL, in_bubble=?5, is_sfx=?6, source_text=?7, translated_text=?8, manual_edited=1, updated_at=?9, style_json=?11 WHERE id=?10",
            params![bx, by, bw, bh, i64::from(targets.iter().any(|r| r.6)), i64::from(targets.iter().all(|r| r.7)), merged_src, merged_tr, now, keep_id, serde_json::Value::Object(keep_style).to_string()],
        )?;
        for dropped in &targets[1..] {
            tx.execute("UPDATE issue_markers SET region_id = ?1 WHERE region_id = ?2", params![keep_id, dropped.0])?;
            tx.execute("DELETE FROM regions WHERE id = ?1", params![dropped.0])?;
        }
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}

pub use crate::db::repo_workbench_sync::{set_page_locked, sync_page_regions_snapshot};
