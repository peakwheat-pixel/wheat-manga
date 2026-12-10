use std::collections::{BTreeMap, HashSet};

use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::models::PageItem;
use crate::db::models_pipeline::RegionItem;
use crate::db::pool::DbManager;
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_workbench::{clamp_bbox, ensure_page_unlocked, sanitize_style_nums, validate_region_enums};
use crate::error::{AppError, AppResult};

/// 切换整页锁定状态；刻意不更新 pages.updated_at，避免触发擦除底图重载与撤销基线误失效
pub fn set_page_locked(db: &DbManager, page_id: String, locked: bool) -> AppResult<PageItem> {
    let pid = page_id.clone();
    let paths = db.paths().clone();
    db.write(move |conn| {
        let affected = conn.execute(
            "UPDATE pages SET page_locked = ?1 WHERE id = ?2",
            params![if locked { 1 } else { 0 }, page_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound("目标页面不存在".to_string()));
        }
        conn.query_row(
            "SELECT id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip,
                    status, translate_status, inpaint_status, error_stage, error_message,
                    page_locked, is_trashed, clean_image_path, updated_at
             FROM pages WHERE id = ?1",
            params![pid],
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
        )
        .map_err(AppError::from)
    })
}

/// 页面级撤销/重做整页气泡快照持久化：校验版本基线、拒绝删除锁定气泡，先 UPSERT 再删多余项
pub fn sync_page_regions_snapshot(
    db: &DbManager,
    page_id: String,
    expected_page_updated_at: String,
    regions: Vec<RegionItem>,
) -> AppResult<Vec<RegionItem>> {
    sync_checked(db, page_id, expected_page_updated_at, regions, None)
}

#[derive(serde::Deserialize)]
pub struct IssueLink {
    pub id: String,
    pub region_id: Option<String>,
}

pub struct SnapshotGuard {
    pub expected_regions: Vec<RegionItem>,
    pub expected_links: Vec<IssueLink>,
    pub links: Vec<IssueLink>,
}

fn checked_links(rows: &[IssueLink]) -> AppResult<BTreeMap<String, Option<String>>> {
    let links: BTreeMap<_, _> = rows.iter().map(|r| (r.id.clone(), r.region_id.clone())).collect();
    if links.len() != rows.len() {
        return Err(AppError::Validation("快照包含重复打点".into()));
    }
    Ok(links)
}

impl SnapshotGuard {
    fn verify(&self, tx: &rusqlite::Transaction<'_>, page: &str) -> AppResult<()> {
        let mut q = tx.prepare("SELECT id,updated_at FROM regions WHERE page_id=?1")?;
        let actual = q
            .query_map([page], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let expected: BTreeMap<_, _> = self
            .expected_regions
            .iter()
            .map(|r| (r.id.clone(), r.updated_at.clone()))
            .collect();
        let mut q = tx.prepare("SELECT id,region_id FROM issue_markers WHERE page_id=?1")?;
        let links = q
            .query_map([page], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        if actual != expected
            || expected.len() != self.expected_regions.len()
            || links != checked_links(&self.expected_links)?
            || links.keys().ne(checked_links(&self.links)?.keys())
        {
            return Err(AppError::Validation(format!(
                "{STALE_HISTORY_PREFIX}气泡或问题打点已变更，请刷新后重新编辑"
            )));
        }
        Ok(())
    }
}

/// 撤销基线已过期这类错误的固定标记：前端按它判断是否放弃撤销并重新加载，不依赖中文文案
pub const STALE_HISTORY_PREFIX: &str = "history_stale: ";

pub fn sync_checked(
    db: &DbManager,
    page_id: String,
    expected_page_updated_at: String,
    regions: Vec<RegionItem>,
    guard: Option<SnapshotGuard>,
) -> AppResult<Vec<RegionItem>> {
    for r in &regions {
        if r.page_id != page_id {
            return Err(AppError::Validation("快照内包含非当前页面的气泡".to_string()));
        }
        validate_region_enums(&r.writing_mode, &r.text_align, &r.inpaint_mode)?;
    }
    let pid = page_id.clone();
    db.write(move |conn| {
        let tx=conn.transaction()?;
        ensure_page_unlocked(&tx, &page_id)?;
        let actual_updated_at: Option<String> = tx
            .query_row("SELECT updated_at FROM pages WHERE id = ?1", params![page_id], |r| r.get(0))
            .optional()?;
        let Some(cur_ts) = actual_updated_at else {
            return Err(AppError::NotFound(format!("页面不存在: {page_id}")));
        };
        if cur_ts != expected_page_updated_at {
            return Err(AppError::Validation(format!(
                "{STALE_HISTORY_PREFIX}该页已由流水线更新，撤销历史已失效，请基于当前最新内容继续编辑"
            )));
        }

        if let Some(g)=&guard {g.verify(&tx,&page_id)?;}
        let keep_set: HashSet<&str> = regions.iter().map(|r| r.id.as_str()).collect();
        if keep_set.len() != regions.len() {
            return Err(AppError::Validation("快照含重复气泡 ID".into()));
        }
        for id in &keep_set {
            let foreign: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM regions WHERE id=?1 AND page_id<>?2)",
                params![id, page_id], |r| r.get(0))?;
            if foreign { return Err(AppError::Validation("快照气泡属于其他页面".into())); }
        }
        let existing_rows: Vec<(String, i64, i64, i64)> = {
            let mut stmt = tx.prepare(
                "SELECT id, translation_locked, inpaint_locked, region_locked FROM regions WHERE page_id = ?1",
            )?;
            let rows = stmt.query_map(params![page_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for (eid, tl, il, rl) in &existing_rows {
            if !keep_set.contains(eid.as_str()) && (*tl != 0 || *il != 0 || *rl != 0) {
                return Err(AppError::Validation(
                    "无法通过撤销/重做删除已锁定的气泡（译锁/擦锁/框锁），请先解锁".to_string(),
                ));
            }
        }

        let now = Utc::now().to_rfc3339();
        for (idx, r) in regions.iter().enumerate() {
            let (bx, by, bw, bh) = clamp_bbox(r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h);
            let (lh, ls, sw, rot, fs) = sanitize_style_nums(
                r.line_height,
                r.letter_spacing,
                r.stroke_width,
                r.rotation,
                r.font_size,
            );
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
        for (eid, _, _, _) in existing_rows {
            if !keep_set.contains(eid.as_str()) {
                tx.execute("DELETE FROM regions WHERE id = ?1", params![eid])?;
            }
        }
        if let Some(g)=guard {
            for link in g.links {
                if link.region_id.as_deref().is_some_and(|id|!keep_set.contains(id)){
                    return Err(AppError::Validation("快照打点关联不属于当前页面".into()));
                }
                tx.execute("UPDATE issue_markers SET region_id=?1 WHERE id=?2 AND page_id=?3",params![link.region_id,link.id,page_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    })?;
    list_page_regions(db, &pid)
}
