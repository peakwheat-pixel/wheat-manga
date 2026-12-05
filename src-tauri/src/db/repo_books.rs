use chrono::Utc;
use rusqlite::{params, OptionalExtension, Row};

use crate::db::models::{BookSummary, PageItem};
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

fn map_book_summary(row: &Row<'_>) -> rusqlite::Result<BookSummary> {
    Ok(BookSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        source_type: row.get(2)?,
        source_path: row.get(3)?,
        language_hint: row.get(4)?,
        page_count: row.get(5)?,
        cover_page_id: row.get(6)?,
        sfx_policy: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        done_count: row.get(10)?,
        failed_count: row.get(11)?,
    })
}

#[derive(Debug, Clone)]
pub struct NewPageInput {
    pub id: String,
    pub page_index: i64,
    pub rel_path: String,
    pub width: i64,
    pub height: i64,
    pub is_webtoon_strip: bool,
}

#[derive(Debug, Clone)]
pub struct NewBookInput {
    pub id: String,
    pub title: String,
    pub source_type: String,
    pub source_path: String,
    pub language_hint: String,
    pub sfx_policy: String,
    pub pages: Vec<NewPageInput>,
}

/// 写入新导入书籍及其页面索引（仅写引用，绝不复制原文件；持来源提交锁防导出替换竞态）
pub fn insert_imported_book(db: &DbManager, input: NewBookInput) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    insert_scanned_book(db, input)
}

pub(crate) fn insert_scanned_book(db: &DbManager, input: NewBookInput) -> AppResult<BookSummary> {
    let book_id = input.id.clone();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let exists: Option<String> = conn
            .query_row(
                "SELECT id FROM books WHERE source_path = ?1",
                params![input.source_path],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(AppError::Validation("该漫画来源已存在于书架中，无需重复导入".to_string()));
        }

        let tx = conn.transaction()?;
        let cover_page_id = input.pages.first().map(|p| p.id.clone());
        let page_count = input.pages.len() as i64;

        tx.execute(
            "INSERT INTO books (id, title, source_type, source_path, language_hint, page_count, cover_page_id, sfx_policy, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                input.id,
                input.title,
                input.source_type,
                input.source_path,
                input.language_hint,
                page_count,
                cover_page_id,
                input.sfx_policy,
                now,
                now
            ],
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO pages (id, book_id, page_index, rel_path, width, height, is_webtoon_strip, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for p in &input.pages {
                stmt.execute(params![
                    p.id,
                    input.id,
                    p.page_index,
                    p.rel_path,
                    p.width,
                    p.height,
                    if p.is_webtoon_strip { 1 } else { 0 },
                    now
                ])?;
            }
        }

        tx.execute(
            "INSERT INTO reading_state (book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at)
             VALUES (?1, 0, 0, 'rtl', 'single', '[]', ?2)",
            params![input.id, now],
        )?;

        tx.commit()?;
        Ok(())
    })?;
    db.invalidate_source_overlap();

    get_book_summary(db, &book_id)?
        .ok_or_else(|| AppError::NotFound("导入后未找到书籍记录".to_string()))
}

pub fn list_books(db: &DbManager) -> AppResult<Vec<BookSummary>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT b.id, b.title, b.source_type, b.source_path, b.language_hint, b.page_count,
                    b.cover_page_id, b.sfx_policy, b.created_at, b.updated_at,
                    COALESCE(SUM(CASE WHEN p.status = 'done' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN p.status = 'failed' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0)
             FROM books b
             LEFT JOIN pages p ON p.book_id = b.id
             GROUP BY b.id
             ORDER BY b.updated_at DESC",
        )?;

        let rows = stmt.query_map([], map_book_summary)?;

        let mut list = Vec::new();
        for item in rows {
            list.push(item?);
        }
        Ok(list)
    })
}

pub fn get_book_summary(db: &DbManager, book_id: &str) -> AppResult<Option<BookSummary>> {
    db.read(|conn| {
        conn.query_row(
            "SELECT b.id, b.title, b.source_type, b.source_path, b.language_hint, b.page_count,
                    b.cover_page_id, b.sfx_policy, b.created_at, b.updated_at,
                    COALESCE(SUM(CASE WHEN p.status = 'done' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN p.status = 'failed' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0)
             FROM books b
             LEFT JOIN pages p ON p.book_id = b.id
             WHERE b.id = ?1
             GROUP BY b.id",
            params![book_id],
            map_book_summary,
        )
        .optional()
        .map_err(AppError::from)
    })
}

pub fn list_pages(db: &DbManager, book_id: &str) -> AppResult<Vec<PageItem>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, book_id, page_index, rel_path, width, height, is_webtoon_strip,
                    status, translate_status, inpaint_status, error_stage, error_message,
                    page_locked, is_trashed, clean_image_path, updated_at
             FROM pages
             WHERE book_id = ?1 AND is_trashed = 0
             ORDER BY page_index ASC",
        )?;
        let rows = stmt.query_map(params![book_id], |row| {
            let clean_image_path: Option<String> = row.get(14)?;
            let clean_file_missing = clean_image_path.as_deref().is_some_and(|rel| {
                !db.paths()
                    .resolve_clean_image(rel)
                    .is_some_and(|abs| abs.is_file())
            });
            Ok(PageItem {
                id: row.get(0)?,
                book_id: row.get(1)?,
                page_index: row.get(2)?,
                rel_path: row.get(3)?,
                width: row.get(4)?,
                height: row.get(5)?,
                is_webtoon_strip: row.get::<_, i64>(6)? != 0,
                status: row.get(7)?,
                translate_status: row.get(8)?,
                inpaint_status: row.get(9)?,
                error_stage: row.get(10)?,
                error_message: row.get(11)?,
                page_locked: row.get::<_, i64>(12)? != 0,
                is_trashed: row.get::<_, i64>(13)? != 0,
                clean_image_path,
                clean_file_missing,
                updated_at: row.get(15)?,
            })
        })?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn update_book_options(
    db: &DbManager,
    book_id: String,
    language_hint: String,
    sfx_policy: String,
) -> AppResult<()> {
    if !matches!(language_hint.as_str(), "auto" | "ja" | "ko") {
        return Err(AppError::Validation("不支持的语言提示枚举".to_string()));
    }
    if !matches!(sfx_policy.as_str(), "skip" | "translate") {
        return Err(AppError::Validation("不支持的拟声词策略枚举".to_string()));
    }
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            "UPDATE books SET language_hint = ?1, sfx_policy = ?2, updated_at = ?3 WHERE id = ?4",
            params![language_hint, sfx_policy, now, book_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound("书籍不存在".to_string()));
        }
        Ok(())
    })
}

/// 仅删除书架索引与本应用擦除缓存，严禁删除用户磁盘原始文件
pub fn delete_book(db: &DbManager, book_id: String) -> AppResult<()> {
    if book_id.is_empty() || !book_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(AppError::Validation("非法的书籍 ID 格式".to_string()));
    }
    let _guard = db.lock_source_commit();
    let cache_dir = db.paths().checked_book_cache(&book_id)?;
    db.reject_referenced_target(&cache_dir)?;
    db.write(move |conn| {
        let affected = conn.execute("DELETE FROM books WHERE id = ?1", params![book_id])?;
        if affected == 0 {
            return Err(AppError::NotFound("书籍不存在".to_string()));
        }
        Ok(())
    })?;
    if cache_dir.exists() {
        let _ = std::fs::remove_dir_all(cache_dir);
    }
    db.invalidate_source_overlap();
    Ok(())
}
