use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::db::models::PageItem;
use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::{CreateRegionInput, MergeRegionsInput, UpdateRegionInput};
use crate::db::pool::DbManager;
use crate::db::repo_regions::{get_region, list_page_regions};
use crate::error::{AppError, AppResult};

fn ensure_page_unlocked(conn: &Connection, page_id: &str) -> AppResult<()> {
    let locked: Option<i64> = conn
        .query_row("SELECT page_locked FROM pages WHERE id = ?1", params![page_id], |r| r.get(0))
        .optional()?;
    match locked {
        None => Err(AppError::NotFound(format!("页面不存在: {page_id}"))),
        Some(1) => Err(AppError::Validation("当前页已整页锁定（page_locked），请先解锁后再编辑".to_string())),
        Some(_) => Ok(()),
    }
}

fn clamp_bbox(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let cx = if x.is_finite() { x.clamp(0.0, 0.995) } else { 0.0 };
    let cy = if y.is_finite() { y.clamp(0.0, 0.995) } else { 0.0 };
    let cw = if w.is_finite() { w.clamp(0.005, 1.0 - cx) } else { 0.05 };
    let ch = if h.is_finite() { h.clamp(0.005, 1.0 - cy) } else { 0.05 };
    (cx, cy, cw, ch)
}

fn validate_region_enums(writing_mode: &str, text_align: &str, inpaint_mode: &str) -> AppResult<()> {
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

fn sanitize_style_nums(lh: f64, ls: f64, sw: f64, rot: f64, fs: Option<f64>) -> (f64, f64, f64, f64, Option<f64>) {
    (
        if lh.is_finite() { lh.clamp(0.8, 3.0) } else { 1.25 },
        if ls.is_finite() { ls.clamp(-0.2, 1.0) } else { 0.0 },
        if sw.is_finite() { sw.clamp(0.0, 12.0) } else { 0.0 },
        if rot.is_finite() { rot.clamp(-180.0, 180.0) } else { 0.0 },
        fs.filter(|v| v.is_finite()).map(|v| v.clamp(6.0, 240.0)),
    )
}

pub fn set_page_locked(db: &DbManager, page_id: String, locked: bool) -> AppResult<PageItem> {
    let pid = page_id.clone();
    let paths = db.paths().clone();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            "UPDATE pages SET page_locked = ?1, updated_at = ?2 WHERE id = ?3",
            params![if locked { 1 } else { 0 }, now, page_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound("目标页面不存在".to_string()));
        }
        conn.query_row(
            "SELECT id, book_id, page_index, rel_path, width, height, is_webtoon_strip,
                    status, translate_status, inpaint_status, error_stage, error_message,
                    page_locked, is_trashed, clean_image_path, updated_at
             FROM pages WHERE id = ?1",
            params![pid],
            |row| {
                let clean: Option<String> = row.get(14)?;
                let missing = clean.as_deref().is_some_and(|r| !paths.resolve_clean_image(r).is_some_and(|a| a.is_file()));
                Ok(PageItem {
                    id: row.get(0)?, book_id: row.get(1)?, page_index: row.get(2)?, rel_path: row.get(3)?,
                    width: row.get(4)?, height: row.get(5)?, is_webtoon_strip: row.get::<_, i64>(6)? != 0,
                    status: row.get(7)?, translate_status: row.get(8)?, inpaint_status: row.get(9)?,
                    error_stage: row.get(10)?, error_message: row.get(11)?, page_locked: row.get::<_, i64>(12)? != 0,
                    is_trashed: row.get::<_, i64>(13)? != 0, clean_image_path: clean, clean_file_missing: missing,
                    updated_at: row.get(15)?,
                })
            },
        )
        .map_err(AppError::from)
    })
}

pub fn create_region(db: &DbManager, input: CreateRegionInput) -> AppResult<RegionItem> {
    validate_region_enums(&input.writing_mode, "center", "lama")?;
    let (bx, by, bw, bh) = clamp_bbox(input.bbox_x, input.bbox_y, input.bbox_w, input.bbox_h);
    let rid = Uuid::new_v4().to_string();
    let rid_q = rid.clone();
    db.write(move |conn| {
        ensure_page_unlocked(conn, &input.page_id)?;
        let now = Utc::now().to_rfc3339();
        let next_order: i64 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM regions WHERE page_id = ?1",
            params![input.page_id],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT INTO regions (id, page_id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h,
                                  in_bubble, is_sfx, source_text, translated_text, writing_mode,
                                  text_color, line_height, text_align, inpaint_mode, manual_edited, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, '#000000', 1.25, 'center', 'lama', 1, ?13)",
            params![
                rid, input.page_id, next_order, bx, by, bw, bh,
                i64::from(input.in_bubble), i64::from(input.is_sfx),
                input.source_text.unwrap_or_default(), input.translated_text.unwrap_or_default(),
                input.writing_mode, now
            ],
        )?;
        Ok(())
    })?;
    get_region(db, &rid_q)?.ok_or_else(|| AppError::NotFound("新建气泡查询失败".to_string()))
}

pub fn update_region(db: &DbManager, input: UpdateRegionInput) -> AppResult<RegionItem> {
    validate_region_enums(&input.writing_mode, &input.text_align, &input.inpaint_mode)?;
    let (bx, by, bw, bh) = clamp_bbox(input.bbox_x, input.bbox_y, input.bbox_w, input.bbox_h);
    let (lh, ls, sw, rot, fs) = sanitize_style_nums(input.line_height, input.letter_spacing, input.stroke_width, input.rotation, input.font_size);
    let rid_q = input.id.clone();
    db.write(move |conn| {
        let page_id: String = conn
            .query_row("SELECT page_id FROM regions WHERE id = ?1", params![input.id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| AppError::NotFound("目标气泡不存在".to_string()))?;
        ensure_page_unlocked(conn, &page_id)?;
        let now = Utc::now().to_rfc3339();
        let font_fam = input.font_family.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let tc = if input.text_color.trim().is_empty() { "#000000".to_string() } else { input.text_color.trim().to_string() };
        conn.execute(
            "UPDATE regions SET bbox_x=?1, bbox_y=?2, bbox_w=?3, bbox_h=?4, in_bubble=?5, is_sfx=?6,
                source_text=?7, translated_text=?8, font_family=?9, font_size=?10, writing_mode=?11,
                text_color=?12, stroke_color=?13, bg_color=?14, stroke_width=?15, rotation=?16,
                line_height=?17, letter_spacing=?18, text_align=?19, inpaint_mode=?20,
                translation_locked=?21, inpaint_locked=?22, region_locked=?23, manual_edited=?24, updated_at=?25
             WHERE id=?26",
            params![
                bx, by, bw, bh, i64::from(input.in_bubble), i64::from(input.is_sfx),
                input.source_text, input.translated_text, font_fam, fs, input.writing_mode,
                tc, input.stroke_color.filter(|s| !s.trim().is_empty()), input.bg_color.filter(|s| !s.trim().is_empty()),
                sw, rot, lh, ls, input.text_align, input.inpaint_mode,
                i64::from(input.translation_locked), i64::from(input.inpaint_locked),
                i64::from(input.region_locked), i64::from(input.manual_edited), now, input.id
            ],
        )?;
        Ok(())
    })?;
    get_region(db, &rid_q)?.ok_or_else(|| AppError::NotFound("更新后气泡不存在".to_string()))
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
            let mut stmt = tx.prepare("SELECT id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h, in_bubble, is_sfx, source_text, translated_text, translation_locked, inpaint_locked, region_locked FROM regions WHERE page_id = ?1 ORDER BY sort_order ASC")?;
            let rows = stmt.query_map(params![input.page_id], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, i64>(6)? != 0, r.get::<_, i64>(7)? != 0,
                r.get::<_, String>(8)?, r.get::<_, String>(9)?, r.get::<_, i64>(10)? != 0, r.get::<_, i64>(11)? != 0, r.get::<_, i64>(12)? != 0,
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
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "UPDATE regions SET bbox_x=?1, bbox_y=?2, bbox_w=?3, bbox_h=?4, polygon_json=NULL, in_bubble=?5, is_sfx=?6, source_text=?7, translated_text=?8, manual_edited=1, updated_at=?9 WHERE id=?10",
            params![bx, by, bw, bh, i64::from(targets.iter().any(|r| r.6)), i64::from(targets.iter().all(|r| r.7)), merged_src, merged_tr, now, keep_id],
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

/// 页面级撤销/重做整页气泡快照持久化：先 UPSERT 保留 ID 再删多余项，绝不触发 issue_markers 外键置空
pub fn sync_page_regions_snapshot(db: &DbManager, page_id: String, regions: Vec<RegionItem>) -> AppResult<Vec<RegionItem>> {
    for r in &regions {
        if r.page_id != page_id {
            return Err(AppError::Validation("快照内包含非当前页面的气泡".to_string()));
        }
        validate_region_enums(&r.writing_mode, &r.text_align, &r.inpaint_mode)?;
    }
    let pid = page_id.clone();
    db.write(move |conn| {
        ensure_page_unlocked(conn, &page_id)?;
        let tx = conn.transaction()?;
        let now = Utc::now().to_rfc3339();
        for (idx, r) in regions.iter().enumerate() {
            let (bx, by, bw, bh) = clamp_bbox(r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h);
            let (lh, ls, sw, rot, fs) = sanitize_style_nums(r.line_height, r.letter_spacing, r.stroke_width, r.rotation, r.font_size);
            tx.execute(
                "INSERT INTO regions (id, page_id, sort_order, panel_index, bbox_x, bbox_y, bbox_w, bbox_h,
                    polygon_json, in_bubble, is_sfx, source_text, translated_text, font_family, font_size,
                    writing_mode, text_color, stroke_color, bg_color, stroke_width, rotation, line_height,
                    letter_spacing, text_align, style_json, inpaint_mode, translation_locked, inpaint_locked,
                    region_locked, manual_edited, updated_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31)
                 ON CONFLICT(id) DO UPDATE SET
                    sort_order=excluded.sort_order, panel_index=excluded.panel_index, bbox_x=excluded.bbox_x, bbox_y=excluded.bbox_y,
                    bbox_w=excluded.bbox_w, bbox_h=excluded.bbox_h, polygon_json=excluded.polygon_json, in_bubble=excluded.in_bubble,
                    is_sfx=excluded.is_sfx, source_text=excluded.source_text, translated_text=excluded.translated_text,
                    font_family=excluded.font_family, font_size=excluded.font_size, writing_mode=excluded.writing_mode,
                    text_color=excluded.text_color, stroke_color=excluded.stroke_color, bg_color=excluded.bg_color,
                    stroke_width=excluded.stroke_width, rotation=excluded.rotation, line_height=excluded.line_height,
                    letter_spacing=excluded.letter_spacing, text_align=excluded.text_align, style_json=excluded.style_json,
                    inpaint_mode=excluded.inpaint_mode, translation_locked=excluded.translation_locked,
                    inpaint_locked=excluded.inpaint_locked, region_locked=excluded.region_locked,
                    manual_edited=excluded.manual_edited, updated_at=excluded.updated_at",
                params![
                    r.id, page_id, idx as i64, r.panel_index, bx, by, bw, bh, r.polygon_json,
                    i64::from(r.in_bubble), i64::from(r.is_sfx), r.source_text, r.translated_text,
                    r.font_family, fs, r.writing_mode, r.text_color, r.stroke_color, r.bg_color, sw, rot,
                    lh, ls, r.text_align, r.style_json, r.inpaint_mode, i64::from(r.translation_locked),
                    i64::from(r.inpaint_locked), i64::from(r.region_locked), i64::from(r.manual_edited), now
                ],
            )?;
        }
        let keep_set: HashSet<&str> = regions.iter().map(|r| r.id.as_str()).collect();
        let existing_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM regions WHERE page_id = ?1")?;
            let rows = stmt.query_map(params![page_id], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for eid in existing_ids {
            if !keep_set.contains(eid.as_str()) {
                tx.execute("DELETE FROM regions WHERE id = ?1", params![eid])?;
            }
        }
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}
