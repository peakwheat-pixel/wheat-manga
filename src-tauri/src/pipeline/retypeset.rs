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
            "SELECT id, bbox_w, bbox_h, text_color, style_json, manual_edited
             FROM regions
             WHERE page_id = ?1 AND region_locked = 0",
        )?;
        let rows: Vec<(String, f64, f64, String, String, i64)> = stmt
            .query_map(params![pid], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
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
            for (rid, bw, bh, cur_tc, raw_style, manual_edited) in rows {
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
                        if lang_hint == "ko" || bw > bh * 1.15 {
                            "horizontal"
                        } else {
                            "vertical"
                        }
                    }
                };
                let tc = if defaults.auto_text_color {
                    cur_tc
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
    tokio::task::spawn_blocking(move || apply_typeset_to_page(&db_c, &pid, true))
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

/// 批量按「翻译设置」对整本书或指定页执行重新排版渲染
pub fn apply_typeset_to_scope(
    db: &DbManager,
    book_id: &str,
    only_page_id: Option<&str>,
    override_manual: bool,
) -> AppResult<(usize, usize)> {
    let pages = repo_books::list_pages(db, book_id)?;
    let targets: Vec<_> = if let Some(pid) = only_page_id {
        pages.into_iter().filter(|p| p.id == pid).collect()
    } else {
        pages
    };
    let mut touched_pages = 0usize;
    let mut updated_regions = 0usize;
    for p in targets {
        if p.page_locked {
            continue;
        }
        let n = apply_typeset_to_page(db, &p.id, override_manual)?;
        touched_pages += 1;
        updated_regions += n;
    }
    Ok((touched_pages, updated_regions))
}
