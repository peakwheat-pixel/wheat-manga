use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::typeset_defaults::read_typeset_defaults;
use crate::db::{repo_books, DbManager};
use crate::error::{AppError, AppResult};

/// 按当前全局「翻译设置」重新计算并写回单页未锁定气泡的排版样式（不改变原文、译文与擦除底图）
pub fn apply_typeset_to_page(db: &DbManager, page_id: &str, override_manual: bool) -> AppResult<usize> {
    let pid = page_id.to_string();
    db.write(move |conn| {
        let page_meta: Option<(String, i64)> = conn
            .query_row(
                "SELECT book_id, page_locked FROM pages WHERE id = ?1",
                params![pid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((book_id, page_locked)) = page_meta else {
            return Err(AppError::NotFound(format!("页面不存在: {pid}")));
        };
        if page_locked != 0 {
            return Ok(0);
        }
        let lang_hint: String = conn
            .query_row("SELECT language_hint FROM books WHERE id = ?1", params![book_id], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| "auto".to_string());

        let defaults = read_typeset_defaults(conn);
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;

        let mut stmt = tx.prepare(
            "SELECT id, bbox_w, bbox_h, text_color, bg_color, style_json, manual_edited
             FROM regions
             WHERE page_id = ?1 AND region_locked = 0",
        )?;
        let rows: Vec<(String, f64, f64, String, Option<String>, String, i64)> = stmt
            .query_map(params![pid], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut updated = 0usize;
        {
            let mut upd = tx.prepare(
                "UPDATE regions
                 SET font_family = ?1,
                     font_size = ?2,
                     writing_mode = ?3,
                     line_height = ?4,
                     text_align = ?5,
                     stroke_color = ?6,
                     stroke_width = ?7,
                     text_color = ?8,
                     style_json = ?9,
                     updated_at = ?10
                 WHERE id = ?11",
            )?;
            for (rid, bw, bh, cur_tc, cur_bg, raw_style, manual_edited) in rows {
                if !override_manual && manual_edited != 0 {
                    continue;
                }
                let fs = if defaults.auto_font_size {
                    None
                } else {
                    Some(defaults.default_font_size)
                };
                let wm = match defaults.default_writing_mode.as_str() {
                    "vertical" => "vertical",
                    "horizontal" => "horizontal",
                    _ => {
                        if matches!(lang_hint.as_str(), "ko" | "en") || bw > bh * 1.15 {
                            "horizontal"
                        } else {
                            "vertical"
                        }
                    }
                };
                let tc = if defaults.auto_text_color {
                    crate::ai::color::normalize_sampled_text_hex(&cur_tc, cur_bg.as_deref())
                } else {
                    defaults.default_text_color.clone()
                };
                let mut style = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw_style)
                    .unwrap_or_default();
                style.insert("block_align".to_string(), serde_json::json!(defaults.block_align));
                let next_style = serde_json::Value::Object(style).to_string();

                upd.execute(params![
                    defaults.font_family,
                    fs,
                    wm,
                    defaults.line_height,
                    defaults.text_align,
                    defaults.stroke_color,
                    defaults.stroke_width,
                    tc,
                    next_style,
                    now,
                    rid,
                ])?;
                updated += 1;
            }
        }
        tx.execute("UPDATE pages SET updated_at = ?1 WHERE id = ?2", params![now, pid])?;
        tx.commit()?;
        Ok(updated)
    })
}

/// 单页重排版与结果上报入口（供流水线 OnlyBranch::Retypeset 调用）
pub async fn run_retypeset_page(db: &std::sync::Arc<DbManager>, page_id: &str) -> AppResult<Vec<String>> {
    use std::time::Instant;
    use crate::pipeline::step_progress::{elapsed_ms_since, report_step};
    let ts_started = Instant::now();
    report_step("typeset", "started", None, Some(page_id), "重新排版渲染");
    let db_c = db.clone();
    let pid = page_id.to_string();
    // 流水线入口不覆盖手动调过样式的气泡（manual_edited = 1），只对未手动编辑的框重新排版；
    // 覆盖手动样式只能由工作台里用户勾选的「重新排版渲染」入口发起
    tokio::task::spawn_blocking(move || apply_typeset_to_page(&db_c, &pid, false))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    report_step("typeset", "done", Some(elapsed_ms_since(ts_started)), Some(page_id), "排版渲染完成");
    let save_started = Instant::now();
    report_step("save", "started", None, Some(page_id), "保存结果");
    let db_l = db.clone();
    let pid_l = page_id.to_string();
    let regs = tokio::task::spawn_blocking(move || crate::db::repo_regions::list_page_regions(&db_l, &pid_l))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    report_step("save", "done", Some(elapsed_ms_since(save_started)), Some(page_id), "保存结果完成");
    Ok(regs.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect())
}

/// 一次重排版涉及的页面：指定了单页就只取该页，否则取整本；整页锁定的页不在范围内
fn typeset_scope_pages(db: &DbManager, book_id: &str, only_page_id: Option<&str>) -> AppResult<Vec<crate::db::models::PageItem>> {
    let pages = repo_books::list_pages(db, book_id)?;
    Ok(pages
        .into_iter()
        .filter(|p| only_page_id.is_none_or(|pid| p.id == pid) && !p.page_locked)
        .collect())
}

/// 批量按「翻译设置」对整本书或指定页执行重新排版渲染，返回（处理的页数，改写的气泡数）
pub fn apply_typeset_to_scope(
    db: &DbManager,
    book_id: &str,
    only_page_id: Option<&str>,
    override_manual: bool,
) -> AppResult<(usize, usize)> {
    let mut touched_pages = 0usize;
    let mut updated_regions = 0usize;
    for p in typeset_scope_pages(db, book_id, only_page_id)? {
        let n = apply_typeset_to_page(db, &p.id, override_manual)?;
        touched_pages += 1;
        updated_regions += n;
    }
    Ok((touched_pages, updated_regions))
}

/// 只读统计一次重排版会改写的页数与气泡数，返回（页数，气泡数），供确认框显示。
/// 范围与筛选口径同 `apply_typeset_to_scope`：整页锁定的页不计；框锁定的气泡始终不计；
/// `override_manual` 为 false 时手动调过样式的气泡不计
pub fn count_typeset_to_scope(
    db: &DbManager,
    book_id: &str,
    only_page_id: Option<&str>,
    override_manual: bool,
) -> AppResult<(usize, usize)> {
    let pages = typeset_scope_pages(db, book_id, only_page_id)?;
    let page_ids: Vec<String> = pages.iter().map(|p| p.id.clone()).collect();
    let regions = db.read(move |conn| {
        let mut stmt = conn.prepare(
            "SELECT COUNT(*) FROM regions
             WHERE page_id = ?1 AND region_locked = 0 AND (?2 OR manual_edited = 0)",
        )?;
        let mut total = 0usize;
        for pid in &page_ids {
            total += stmt.query_row(params![pid, override_manual], |r| r.get::<_, i64>(0))? as usize;
        }
        Ok(total)
    })?;
    Ok((pages.len(), regions))
}
