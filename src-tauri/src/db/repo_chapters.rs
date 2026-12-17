use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Transaction};

use crate::db::models::ChapterSummary;
use crate::db::pool::DbManager;
use crate::db::repo_books::NewPageInput;
use crate::db::repo_reading_order::{remap_reading_state, visible_pages, OrderChange};
use crate::db::source_guard::remove_cache_file;
use crate::error::{AppError, AppResult};

pub struct NewChapterInput {
    pub id: String,
    pub book_id: String,
    pub title: String,
    pub source_type: String,
    pub source_path: String,
    pub pages: Vec<NewPageInput>,
}

/// 两段式安全重编号整书页面 `page_index`（避开 `UNIQUE(book_id, page_index)` 冲突），并同步章节与书籍统计
pub(crate) fn reindex_book_pages_tx(tx: &Transaction<'_>, book_id: &str) -> AppResult<()> {
    let now = Utc::now().to_rfc3339();
    let ordered_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT p.id
             FROM pages p
             LEFT JOIN chapters c ON c.id = p.chapter_id
             WHERE p.book_id = ?1
             ORDER BY CASE WHEN p.chapter_id IS NULL THEN -1 ELSE COALESCE(c.sort_order, 0) END ASC,
                      p.page_index ASC, p.id ASC",
        )?;
        let rows = stmt.query_map(params![book_id], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    tx.execute(
        "UPDATE pages SET page_index = page_index + 1000000 WHERE book_id = ?1",
        params![book_id],
    )?;
    {
        let mut stmt = tx.prepare("UPDATE pages SET page_index = ?1 WHERE id = ?2")?;
        for (idx, pid) in ordered_ids.iter().enumerate() {
            stmt.execute(params![idx as i64, pid])?;
        }
    }

    tx.execute(
        "UPDATE chapters
         SET page_count = (SELECT COUNT(*) FROM pages WHERE chapter_id = chapters.id AND is_trashed = 0),
             updated_at = ?1
         WHERE book_id = ?2",
        params![now, book_id],
    )?;

    let first_page: Option<String> = tx
        .query_row(
            "SELECT id FROM pages WHERE book_id = ?1 AND is_trashed = 0 ORDER BY page_index ASC LIMIT 1",
            params![book_id],
            |r| r.get(0),
        )
        .optional()?;
    let cur_cover: Option<String> = tx
        .query_row("SELECT cover_page_id FROM books WHERE id = ?1", params![book_id], |r| r.get(0))
        .optional()?
        .flatten();
    let cover_valid = cur_cover
        .as_deref()
        .map(|cid| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND book_id = ?2 AND is_trashed = 0)",
                params![cid, book_id],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false)
        })
        .unwrap_or(false);
    let next_cover = if cover_valid { cur_cover } else { first_page };
    let total_pages: i64 = tx.query_row(
        "SELECT COUNT(*) FROM pages WHERE book_id = ?1 AND is_trashed = 0",
        params![book_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE books SET page_count = ?1, cover_page_id = ?2, updated_at = ?3 WHERE id = ?4",
        params![total_pages, next_cover, now, book_id],
    )?;
    Ok(())
}

pub fn list_book_chapters(db: &DbManager, book_id: &str) -> AppResult<Vec<ChapterSummary>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT c.id, c.book_id, c.title, c.sort_order, c.source_type, c.source_path, c.page_count,
                    COALESCE(SUM(CASE WHEN p.status = 'done' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN p.status = 'failed' AND p.is_trashed = 0 THEN 1 ELSE 0 END), 0),
                    MIN(CASE WHEN p.is_trashed = 0 THEN p.page_index END),
                    c.created_at, c.updated_at,
                    SUM(CASE WHEN p.status='inpainted' AND p.translate_status='pending' AND p.inpaint_status='done' AND p.is_trashed=0 THEN 1 ELSE 0 END)
             FROM chapters c
             LEFT JOIN pages p ON p.chapter_id = c.id
             WHERE c.book_id = ?1
             GROUP BY c.id
             ORDER BY c.sort_order ASC, c.created_at ASC",
        )?;
        let rows = stmt.query_map(params![book_id], |r| {
            let (title, source_type, source_path, page_count): (String, String, String, i64) = (r.get(2)?, r.get(4)?, r.get(5)?, r.get(6)?);
            let subtitle = crate::media::chapter_parse::derive_chapter_subtitle(&title, &source_type, &source_path, page_count);
            Ok(ChapterSummary {
                id: r.get(0)?, book_id: r.get(1)?, title, subtitle, sort_order: r.get(3)?,
                source_type, source_path, page_count,
                done_count: r.get(7)?, failed_count: r.get(8)?, awaiting_translation: r.get(12)?,
                first_page_index: r.get(9)?, created_at: r.get(10)?, updated_at: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub(crate) fn insert_scanned_chapter(db: &DbManager, input: NewChapterInput) -> AppResult<ChapterSummary> {
    let cid = input.id.clone();
    let bid = input.book_id.clone();
    db.write(move |conn| {
        let book_exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM books WHERE id = ?1)",
            params![input.book_id],
            |r| r.get(0),
        )?;
        if !book_exists {
            return Err(AppError::NotFound("目标书籍不存在".to_string()));
        }
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let next_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM chapters WHERE book_id = ?1",
            params![input.book_id],
            |r| r.get(0),
        )?;
        let base_page_idx: i64 = tx.query_row(
            "SELECT COALESCE(MAX(page_index) + 1, 0) FROM pages WHERE book_id = ?1",
            params![input.book_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO chapters (id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                input.id, input.book_id, input.title, next_order, input.source_type,
                input.source_path, input.pages.len() as i64, now, now
            ],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO pages (id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (idx, p) in input.pages.iter().enumerate() {
                stmt.execute(params![
                    p.id, input.book_id, input.id, base_page_idx + idx as i64, p.rel_path,
                    p.width, p.height, i64::from(p.is_webtoon_strip), now
                ])?;
            }
        }
        reindex_book_pages_tx(&tx, &input.book_id)?;
        tx.commit()?;
        Ok(())
    })?;
    db.invalidate_source_overlap();

    list_book_chapters(db, &bid)?
        .into_iter()
        .find(|c| c.id == cid)
        .ok_or_else(|| AppError::NotFound("新增章节查询失败".to_string()))
}

pub fn rename_chapter(db: &DbManager, chapter_id: String, title: String) -> AppResult<()> {
    let clean = title.trim().to_string();
    if clean.is_empty() {
        return Err(AppError::Validation("章节名不能为空".to_string()));
    }
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let affected = conn.execute(
            "UPDATE chapters SET title = ?1, updated_at = ?2 WHERE id = ?3",
            params![clean, now, chapter_id],
        )?;
        if affected == 0 {
            return Err(AppError::NotFound("章节不存在".to_string()));
        }
        Ok(())
    })
}

pub fn reorder_chapters(db: &DbManager, book_id: String, ordered_chapter_ids: Vec<String>) -> AppResult<()> {
    let seen_cnt = ordered_chapter_ids.iter().collect::<HashSet<_>>().len();
    if seen_cnt != ordered_chapter_ids.len() {
        return Err(AppError::Validation("章节排序列表包含重复 ID".to_string()));
    }
    db.write(move |conn| {
        let seen: HashSet<&str> = ordered_chapter_ids.iter().map(String::as_str).collect();
        let existing: Vec<String> = {
            let mut stmt = conn.prepare("SELECT id FROM chapters WHERE book_id = ?1")?;
            let rows = stmt.query_map(params![book_id], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        if existing.len() != ordered_chapter_ids.len() || existing.iter().any(|id| !seen.contains(id.as_str())) {
            return Err(AppError::Validation("章节排序列表与当前书籍章节不匹配".to_string()));
        }
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let before = visible_pages(&tx, &book_id)?;
        {
            let mut stmt = tx.prepare("UPDATE chapters SET sort_order = ?1, updated_at = ?2 WHERE id = ?3")?;
            for (idx, cid) in ordered_chapter_ids.iter().enumerate() {
                stmt.execute(params![idx as i64, now, cid])?;
            }
        }
        reindex_book_pages_tx(&tx, &book_id)?;
        let after = visible_pages(&tx, &book_id)?;
        if before != after {
            remap_reading_state(&tx, &book_id, &before, &after, OrderChange::Chapters)?;
        }
        tx.commit()?;
        Ok(())
    })
}

pub fn delete_chapter(db: &DbManager, chapter_id: String) -> AppResult<()> {
    let _guard = db.lock_source_commit();
    let (book_id, clean_rels, page_ids): (String, Vec<String>, Vec<String>) = db.read(|conn| {
        let book_id: String = conn
            .query_row("SELECT book_id FROM chapters WHERE id = ?1", params![chapter_id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| AppError::NotFound("章节不存在".to_string()))?;
        let mut stmt = conn.prepare(
            "SELECT clean_image_path FROM pages WHERE chapter_id = ?1 AND clean_image_path IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![chapter_id], |r| r.get::<_, String>(0))?;
        let clean_rels = rows.collect::<Result<Vec<_>, _>>()?;
        let mut ids_stmt = conn.prepare("SELECT id FROM pages WHERE chapter_id = ?1")?;
        let id_rows = ids_stmt.query_map(params![chapter_id], |r| r.get::<_, String>(0))?;
        let page_ids = id_rows.collect::<Result<Vec<_>, _>>()?;
        Ok((book_id, clean_rels, page_ids))
    })?;
    let cid_del = chapter_id.clone();
    let bid_del = book_id.clone();
    // 与 delete_book / reset_quick_workspace 一致：删行与删文件之前先核对引用。
    // 库里有来源解析到缓存目录时（历史导入或外部改动），被当作原件引用的底图不得删除
    for rel in &clean_rels {
        if let Some(abs) = db.paths().resolve_clean_image(rel) {
            db.reject_referenced_cache(&abs)?;
        }
    }
    db.write(move |conn| {
        let tx = conn.transaction()?;
        let before = visible_pages(&tx, &bid_del)?;
        tx.execute("DELETE FROM chapters WHERE id = ?1", params![cid_del])?;
        reindex_book_pages_tx(&tx, &bid_del)?;
        let after = visible_pages(&tx, &bid_del)?;
        if before != after {
            remap_reading_state(&tx, &bid_del, &before, &after, OrderChange::Chapters)?;
        }
        tx.commit()?;
        Ok(())
    })?;
    // 除了 pages 里记着的路径，还要按「书 id + 页 id」的确定路径再删一遍：擦除是先写文件、
    // 后写 clean_image_path 的两步，文件已落盘但路径还没入库时，上面读不到它（N2）
    let mut targets: Vec<std::path::PathBuf> = Vec::new();
    for rel in &clean_rels {
        if let Some(abs) = db.paths().resolve_clean_image(rel) {
            targets.push(abs);
        }
    }
    for pid in &page_ids {
        if let Some(abs) = db.paths().resolve_clean_image(&format!("cache/clean/{book_id}/{pid}.png")) {
            targets.push(abs);
        }
    }
    targets.sort();
    targets.dedup();
    for abs in &targets {
        remove_cache_file(abs);
    }
    db.invalidate_source_overlap();
    Ok(())
}
