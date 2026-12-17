use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use uuid::Uuid;

use crate::db::models::BookSummary;
use crate::db::pool::DbManager;
use crate::db::repo_books::{delete_book, get_book_summary};
use crate::db::repo_tags::set_book_tags_tx;
use crate::db::source_guard::remove_cache_dir;
use crate::error::{AppError, AppResult};

pub(crate) fn validate_opts(lang: &str, sfx: &str) -> AppResult<()> {
    if !matches!(lang, "auto" | "ja" | "ko" | "en") {
        return Err(AppError::Validation("不支持的语言提示枚举".to_string()));
    }
    if !matches!(sfx, "skip" | "translate") {
        return Err(AppError::Validation("不支持的拟声词策略枚举".to_string()));
    }
    Ok(())
}

pub fn create_book(
    db: &DbManager,
    title: String,
    language_hint: String,
    sfx_policy: String,
    description: Option<String>,
    tag_ids: Option<Vec<String>>,
) -> AppResult<BookSummary> {
    let clean_title = title.trim().to_string();
    if clean_title.is_empty() {
        return Err(AppError::Validation("书名不能为空".to_string()));
    }
    validate_opts(&language_hint, &sfx_policy)?;
    let desc = description.unwrap_or_default().trim().to_string();
    let tags = tag_ids.unwrap_or_default();
    let id = Uuid::new_v4().to_string();
    let ret_id = id.clone();
    let source_path = format!("collection://{id}");

    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO books (id, title, source_type, source_path, language_hint, page_count,
                                cover_page_id, sfx_policy, description, is_quick_workspace, created_at, updated_at)
             VALUES (?1, ?2, 'collection', ?3, ?4, 0, NULL, ?5, ?6, 0, ?7, ?8)",
            params![id, clean_title, source_path, language_hint, sfx_policy, desc, now, now],
        )?;
        set_book_tags_tx(&tx, &id, &tags)?;
        let (default_dir, default_layout) = super::repo_reading::resolve_default_reading_prefs(&tx);
        tx.execute(
            "INSERT INTO reading_state (book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at)
             VALUES (?1, 0, 0, ?2, ?3, '[]', ?4)",
            params![id, default_dir, default_layout, now],
        )?;
        tx.commit()?;
        Ok(())
    })?;

    get_book_summary(db, &ret_id)?.ok_or_else(|| AppError::NotFound("创建书籍失败".to_string()))
}

pub fn update_book_meta(
    db: &DbManager,
    book_id: String,
    title: String,
    language_hint: String,
    sfx_policy: String,
    description: Option<String>,
    tag_ids: Option<Vec<String>>,
    cover_page_id: Option<String>,
) -> AppResult<BookSummary> {
    let clean_title = title.trim().to_string();
    if clean_title.is_empty() {
        return Err(AppError::Validation("书名不能为空".to_string()));
    }
    validate_opts(&language_hint, &sfx_policy)?;
    let ret_id = book_id.clone();

    db.write(move |conn| {
        let cur_desc: Option<String> = conn
            .query_row("SELECT description FROM books WHERE id = ?1", params![book_id], |r| r.get(0))
            .optional()?;
        let Some(old_desc) = cur_desc else {
            return Err(AppError::NotFound("书籍不存在".to_string()));
        };
        let next_desc = description.map(|d| d.trim().to_string()).unwrap_or(old_desc);
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;

        if let Some(ref cid) = cover_page_id {
            let valid: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND book_id = ?2 AND is_trashed = 0)",
                params![cid, book_id],
                |r| r.get(0),
            )?;
            if !valid {
                return Err(AppError::Validation("所选封面页不属于该书籍".to_string()));
            }
            tx.execute(
                "UPDATE books SET title=?1, language_hint=?2, sfx_policy=?3, description=?4, cover_page_id=?5, updated_at=?6 WHERE id=?7",
                params![clean_title, language_hint, sfx_policy, next_desc, cid, now, book_id],
            )?;
        } else {
            tx.execute(
                "UPDATE books SET title=?1, language_hint=?2, sfx_policy=?3, description=?4, updated_at=?5 WHERE id=?6",
                params![clean_title, language_hint, sfx_policy, next_desc, now, book_id],
            )?;
        }
        if let Some(ref tids) = tag_ids {
            set_book_tags_tx(&tx, &book_id, tids)?;
        }
        tx.commit()?;
        Ok(())
    })?;

    get_book_summary(db, &ret_id)?.ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))
}

#[derive(Debug, Serialize)]
pub struct BatchDeleteFailure {
    pub book_id: String,
    pub error: String,
}

#[derive(Debug, Default, Serialize)]
pub struct BatchDeleteBooksResult {
    pub removed_book_ids: Vec<String>,
    pub failures: Vec<BatchDeleteFailure>,
}

pub fn batch_delete_books(db: &DbManager, book_ids: Vec<String>) -> BatchDeleteBooksResult {
    let mut result = BatchDeleteBooksResult::default();
    let mut seen = HashSet::new();
    for book_id in book_ids.into_iter().filter(|id| seen.insert(id.clone())) {
        match delete_book(db, book_id.clone()) {
            Ok(()) => result.removed_book_ids.push(book_id),
            Err(error) => result.failures.push(BatchDeleteFailure {
                book_id,
                error: error.to_string(),
            }),
        }
    }
    result
}

pub fn get_or_create_quick_workspace(db: &DbManager) -> AppResult<BookSummary> {
    // 查询与插入在同一个写者任务内完成：并发调用（启动时打开工作区与拖拽导入）不会各自读到「不存在」而插入两行
    let id: String = db.write(move |conn| {
        let existing: Option<String> = conn.query_row(
            "SELECT id FROM books WHERE is_quick_workspace = 1 ORDER BY created_at ASC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let id = Uuid::new_v4().to_string();
        let source_path = format!("quick://{id}");
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO books (id, title, source_type, source_path, language_hint, page_count,
                                cover_page_id, sfx_policy, description, is_quick_workspace, created_at, updated_at)
             VALUES (?1, '快速翻译工作区', 'quick', ?2, 'auto', 0, NULL, 'skip', '用于临时拖入散图或章节快速翻译', 1, ?3, ?4)",
            params![id, source_path, now, now],
        )?;
        let (default_dir, default_layout) = super::repo_reading::resolve_default_reading_prefs(&tx);
        tx.execute(
            "INSERT INTO reading_state (book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at)
             VALUES (?1, 0, 0, ?2, ?3, '[]', ?4)",
            params![id, default_dir, default_layout, now],
        )?;
        tx.commit()?;
        Ok(id)
    })?;

    get_book_summary(db, &id)?.ok_or_else(|| AppError::NotFound("创建快速工作区失败".to_string()))
}

pub fn reset_quick_workspace(db: &DbManager) -> AppResult<BookSummary> {
    let ws = get_or_create_quick_workspace(db)?;
    let _guard = db.lock_source_commit();
    let cache_dir = db.paths().checked_book_cache(&ws.id)?;
    let thumb_dir = db.paths().checked_book_thumb_cache(&ws.id)?;
    db.reject_referenced_cache(&cache_dir)?;

    let wid = ws.id.clone();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM pages WHERE book_id = ?1", params![wid])?;
        tx.execute("DELETE FROM chapters WHERE book_id = ?1", params![wid])?;
        tx.execute(
            "UPDATE books SET page_count = 0, cover_page_id = NULL, updated_at = ?1 WHERE id = ?2",
            params![now, wid],
        )?;
        tx.commit()?;
        Ok(())
    })?;
    remove_cache_dir(&cache_dir);
    remove_cache_dir(&thumb_dir);
    db.invalidate_source_overlap();
    get_book_summary(db, &ws.id)?.ok_or_else(|| AppError::NotFound("快速工作区不存在".to_string()))
}

pub fn promote_quick_workspace(
    db: &DbManager,
    title: String,
    language_hint: String,
    sfx_policy: String,
    tag_ids: Vec<String>,
) -> AppResult<BookSummary> {
    let clean_title = title.trim().to_string();
    if clean_title.is_empty() {
        return Err(AppError::Validation("转存书名不能为空".to_string()));
    }
    validate_opts(&language_hint, &sfx_policy)?;
    let ws = get_or_create_quick_workspace(db)?;
    let wid = ws.id.clone();

    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let new_src = format!("collection://{wid}");
        tx.execute(
            "UPDATE books
             SET title = ?1, source_type = 'collection', source_path = ?2, language_hint = ?3,
                 sfx_policy = ?4, is_quick_workspace = 0, description = '', updated_at = ?5
             WHERE id = ?6",
            params![clean_title, new_src, language_hint, sfx_policy, now, wid],
        )?;
        set_book_tags_tx(&tx, &wid, &tag_ids)?;
        tx.commit()?;
        Ok(())
    })?;

    get_book_summary(db, &ws.id)?.ok_or_else(|| AppError::NotFound("转存后书籍不存在".to_string()))
}
