use std::collections::HashMap;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use crate::db::models::{BookSummary, PageItem, TagItem};
use crate::db::pool::DbManager;
use crate::db::source_guard::remove_cache_dir;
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
        description: row.get(8)?,
        is_quick_workspace: row.get::<_, i64>(9)? != 0,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        done_count: row.get(12)?,
        failed_count: row.get(13)?,
        chapter_count: row.get(14)?,
        chinese_title: row.get(15)?,
        tags: Vec::new(),
    })
}

fn load_tags_map(conn: &Connection, only_book_id: Option<&str>) -> AppResult<HashMap<String, Vec<TagItem>>> {
    let mut map: HashMap<String, Vec<TagItem>> = HashMap::new();
    let base = "SELECT bt.book_id, t.id, t.name, t.color, t.created_at
                FROM book_tags bt JOIN tags t ON t.id = bt.tag_id";
    if let Some(bid) = only_book_id {
        let mut stmt = conn.prepare(&format!("{base} WHERE bt.book_id = ?1 ORDER BY t.name ASC"))?;
        for row in stmt.query_map(params![bid], |r| {
            Ok((r.get::<_, String>(0)?, TagItem { id: r.get(1)?, name: r.get(2)?, color: r.get(3)?, created_at: r.get(4)? }))
        })? {
            let (b, t) = row?;
            map.entry(b).or_default().push(t);
        }
    } else {
        let mut stmt = conn.prepare(&format!("{base} ORDER BY t.name ASC"))?;
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, TagItem { id: r.get(1)?, name: r.get(2)?, color: r.get(3)?, created_at: r.get(4)? }))
        })? {
            let (b, t) = row?;
            map.entry(b).or_default().push(t);
        }
    }
    Ok(map)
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
    super::repo_books_meta::validate_opts(&input.language_hint, &input.sfx_policy)?;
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
                input.id, input.title, input.source_type, input.source_path, input.language_hint,
                page_count, cover_page_id, input.sfx_policy, now, now
            ],
        )?;

        let auto_chapter_id = (!input.pages.is_empty()
            && matches!(input.source_type.as_str(), "folder" | "zip" | "cbz" | "pdf" | "images"))
            .then(|| Uuid::new_v4().to_string());
        if let Some(ref cid) = auto_chapter_id {
            let ch_title = if input.title.trim().is_empty() { "第 1 话" } else { input.title.trim() };
            tx.execute(
                "INSERT INTO chapters (id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8)",
                params![cid, input.id, ch_title, input.source_type, input.source_path, page_count, now, now],
            )?;
        }

        {
            let mut stmt = tx.prepare(
                "INSERT INTO pages (id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for p in &input.pages {
                stmt.execute(params![
                    p.id, input.id, auto_chapter_id, p.page_index, p.rel_path,
                    p.width, p.height, i64::from(p.is_webtoon_strip), now
                ])?;
            }
        }

        let (default_dir, default_layout) = super::repo_reading::resolve_default_reading_prefs(&tx);
        tx.execute(
            "INSERT INTO reading_state (book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at)
             VALUES (?1, 0, 0, ?2, ?3, '[]', ?4)",
            params![input.id, default_dir, default_layout, now],
        )?;

        if input.source_type == "folder" {
            if let Some(cid) = auto_chapter_id {
                let n = super::folder_chapters::split_tx(&tx, &input.id, &cid, &input.source_path, &now)?;
                if n > 1 {
                    tx.execute("UPDATE books SET cover_page_id=(SELECT id FROM pages WHERE book_id=?1 ORDER BY page_index LIMIT 1) WHERE id=?1", [&input.id])?;
                    tx.execute("UPDATE reading_state SET current_page_index=0 WHERE book_id=?1", [&input.id])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    })?;
    db.invalidate_source_overlap();

    get_book_summary(db, &book_id)?
        .ok_or_else(|| AppError::NotFound("导入后未找到书籍记录".to_string()))
}

const BOOK_SELECT_SQL: &str = "
    SELECT b.id, b.title, b.source_type, b.source_path, b.language_hint, b.page_count,
           b.cover_page_id, b.sfx_policy, b.description, b.is_quick_workspace,
           b.created_at, b.updated_at,
           COALESCE(SUM(CASE WHEN p.status = 'done' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
           COALESCE(SUM(CASE WHEN p.status = 'failed' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
           (SELECT COUNT(*) FROM chapters c WHERE c.book_id = b.id),
           COALESCE((SELECT chinese_title FROM book_titles t WHERE t.book_id=b.id), '')
    FROM books b
    LEFT JOIN pages p ON p.book_id = b.id";

pub fn list_books(db: &DbManager) -> AppResult<Vec<BookSummary>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(&format!("{BOOK_SELECT_SQL} GROUP BY b.id ORDER BY b.updated_at DESC"))?;
        let mut tags_map = load_tags_map(conn, None)?;
        let rows = stmt.query_map([], map_book_summary)?;
        let mut list = Vec::new();
        for item in rows {
            let mut b = item?;
            if let Some(ts) = tags_map.remove(&b.id) {
                b.tags = ts;
            }
            list.push(b);
        }
        Ok(list)
    })
}

pub fn get_book_summary(db: &DbManager, book_id: &str) -> AppResult<Option<BookSummary>> {
    db.read(|conn| {
        let mut book = conn
            .query_row(&format!("{BOOK_SELECT_SQL} WHERE b.id = ?1 GROUP BY b.id"), params![book_id], map_book_summary)
            .optional()?;
        if let Some(ref mut b) = book {
            let mut tags_map = load_tags_map(conn, Some(&b.id))?;
            if let Some(ts) = tags_map.remove(&b.id) {
                b.tags = ts;
            }
        }
        Ok(book)
    })
}

pub fn list_pages(db: &DbManager, book_id: &str) -> AppResult<Vec<PageItem>> {
    let known_clean = db.paths().list_clean_filenames(book_id);
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip,
                    status, translate_status, inpaint_status, error_stage, error_message,
                    page_locked, is_trashed, clean_image_path, updated_at
             FROM pages
             WHERE book_id = ?1 AND is_trashed = 0
             ORDER BY page_index ASC",
        )?;
        let rows = stmt.query_map(params![book_id], |row| {
            let clean_image_path: Option<String> = row.get(15)?;
            let clean_file_missing = clean_image_path.as_deref().is_some_and(|rel| {
                db.paths().is_clean_image_missing(rel, book_id, &known_clean)
            });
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
                clean_image_path,
                clean_file_missing,
                updated_at: row.get(16)?,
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
    super::repo_books_meta::validate_opts(&language_hint, &sfx_policy)?;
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

/// 仅删除书架索引与本应用擦除/缩略图缓存，严禁删除用户磁盘原始文件
pub fn delete_book(db: &DbManager, book_id: String) -> AppResult<()> {
    if book_id.is_empty() || !book_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(AppError::Validation("非法的书籍 ID 格式".to_string()));
    }
    let _guard = db.lock_source_commit();
    let cache_dir = db.paths().checked_book_cache(&book_id)?;
    let thumb_dir = db.paths().checked_book_thumb_cache(&book_id)?;
    db.reject_referenced_cache(&cache_dir)?;
    db.write(move |conn| {
        let affected = conn.execute("DELETE FROM books WHERE id = ?1", params![book_id])?;
        if affected == 0 {
            return Err(AppError::NotFound("书籍不存在".to_string()));
        }
        Ok(())
    })?;
    remove_cache_dir(&cache_dir);
    remove_cache_dir(&thumb_dir);
    db.invalidate_source_overlap();
    Ok(())
}
