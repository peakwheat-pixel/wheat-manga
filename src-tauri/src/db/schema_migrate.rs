use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

const CREATE_CHAPTERS_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS chapters (
  id          TEXT PRIMARY KEY,
  book_id     TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  title       TEXT NOT NULL,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  source_type TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
  source_path TEXT NOT NULL,
  page_count  INTEGER NOT NULL DEFAULT 0,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chapters_book_order ON chapters(book_id, sort_order);

CREATE TABLE IF NOT EXISTS tags (
  id         TEXT PRIMARY KEY,
  name       TEXT NOT NULL UNIQUE,
  color      TEXT NOT NULL DEFAULT '#64748b',
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS book_tags (
  book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  tag_id  TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY(book_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_book_tags_tag ON book_tags(tag_id);
"#;

const BOOKS_NEW_DDL: &str = r#"
CREATE TABLE books_new (
  id                 TEXT PRIMARY KEY,
  title              TEXT NOT NULL,
  source_type        TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images', 'collection', 'quick')),
  source_path        TEXT NOT NULL UNIQUE,
  language_hint      TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto', 'ja', 'ko', 'en')),
  page_count         INTEGER NOT NULL DEFAULT 0,
  cover_page_id      TEXT,
  sfx_policy         TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip', 'translate')),
  description        TEXT NOT NULL DEFAULT '',
  is_quick_workspace INTEGER NOT NULL DEFAULT 0,
  created_at         TEXT NOT NULL,
  updated_at         TEXT NOT NULL
)"#;

const PAGES_NEW_DDL: &str = r#"
CREATE TABLE pages_new (
  id                TEXT PRIMARY KEY,
  book_id           TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
  chapter_id        TEXT REFERENCES chapters(id) ON DELETE CASCADE,
  page_index        INTEGER NOT NULL,
  rel_path          TEXT NOT NULL,
  width             INTEGER NOT NULL DEFAULT 0,
  height            INTEGER NOT NULL DEFAULT 0,
  is_webtoon_strip  INTEGER NOT NULL DEFAULT 0,
  status            TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'detected', 'ocr_done', 'translated', 'inpainted', 'done', 'failed')),
  translate_status  TEXT NOT NULL DEFAULT 'pending'
                    CHECK (translate_status IN ('pending', 'done', 'skipped', 'failed')),
  inpaint_status    TEXT NOT NULL DEFAULT 'pending'
                    CHECK (inpaint_status IN ('pending', 'done', 'skipped', 'failed')),
  error_stage       TEXT,
  error_message     TEXT,
  page_locked       INTEGER NOT NULL DEFAULT 0,
  is_trashed        INTEGER NOT NULL DEFAULT 0,
  clean_image_path  TEXT,
  updated_at        TEXT NOT NULL,
  UNIQUE(book_id, page_index)
)"#;

fn table_cols(conn: &Connection, table: &str) -> AppResult<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let mut cols = HashSet::new();
    for r in rows {
        cols.insert(r?);
    }
    Ok(cols)
}

pub fn check_foreign_keys(conn: &Connection) -> AppResult<()> {
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let mut rows = stmt.query([])?;
    if rows.next()?.is_some() {
        return Err(AppError::Validation("数据库外键引用一致性校验失败".to_string()));
    }
    Ok(())
}

/// 幂等迁移旧版 v1 SQLite 库至 P1-A（books 扩展、pages.chapter_id、chapters/tags/book_tags），严禁丢失存量数据
pub fn migrate_if_needed(conn: &Connection) -> AppResult<()> {
    let books_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'books'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(books_sql) = books_sql else {
        return Ok(());
    };

    let book_cols = table_cols(conn, "books")?;
    let page_cols = table_cols(conn, "pages")?;
    let need_books = !books_sql.contains("'collection'")
        || !books_sql.contains("'quick'")
        || !books_sql.contains("'en'")
        || !book_cols.contains("description")
        || !book_cols.contains("is_quick_workspace");
    let need_pages = !page_cols.contains("chapter_id");

    if need_books || need_pages {
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let tx_res = (|| -> AppResult<()> {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CREATE_CHAPTERS_SQL)?;

            if need_books {
                let desc_expr = if book_cols.contains("description") { "COALESCE(description, '')" } else { "''" };
                let quick_expr = if book_cols.contains("is_quick_workspace") { "COALESCE(is_quick_workspace, 0)" } else { "0" };
                tx.execute_batch("DROP TABLE IF EXISTS books_new;")?;
                tx.execute_batch(BOOKS_NEW_DDL)?;
                tx.execute(
                    &format!(
                        "INSERT INTO books_new (id, title, source_type, source_path, language_hint, page_count, cover_page_id, sfx_policy, description, is_quick_workspace, created_at, updated_at)
                         SELECT id, title, source_type, source_path, language_hint, page_count, cover_page_id, sfx_policy, {desc_expr}, {quick_expr}, created_at, updated_at FROM books"
                    ),
                    [],
                )?;
                tx.execute_batch("DROP TABLE books; ALTER TABLE books_new RENAME TO books;")?;
            }

            if need_pages {
                let chap_expr = if page_cols.contains("chapter_id") { "chapter_id" } else { "NULL" };
                tx.execute_batch("DROP TABLE IF EXISTS pages_new;")?;
                tx.execute_batch(PAGES_NEW_DDL)?;
                tx.execute(
                    &format!(
                        "INSERT INTO pages_new (id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip, status, translate_status, inpaint_status, error_stage, error_message, page_locked, is_trashed, clean_image_path, updated_at)
                         SELECT id, book_id, {chap_expr}, page_index, rel_path, width, height, is_webtoon_strip, status, translate_status, inpaint_status, error_stage, error_message, page_locked, is_trashed, clean_image_path, updated_at FROM pages"
                    ),
                    [],
                )?;
                tx.execute_batch(
                    "DROP TABLE pages;
                     ALTER TABLE pages_new RENAME TO pages;
                     CREATE INDEX IF NOT EXISTS idx_pages_book_status ON pages(book_id, status);
                     CREATE INDEX IF NOT EXISTS idx_pages_chapter ON pages(chapter_id, page_index);",
                )?;
            }

            tx.commit()?;
            Ok(())
        })();
        let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        tx_res?;
    }

    backfill_default_chapters(conn)?;
    check_foreign_keys(conn)?;
    Ok(())
}

/// 为单卷直接导入且页面尚未绑定章节的存量书籍自动回填默认首章（幂等零重复）
fn backfill_default_chapters(conn: &Connection) -> AppResult<()> {
    let candidates: Vec<(String, String, String, String, String, String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT b.id, b.title, b.source_type, b.source_path, b.created_at, b.updated_at,
                    COALESCE(SUM(CASE WHEN p.is_trashed = 0 THEN 1 ELSE 0 END), 0)
             FROM books b
             JOIN pages p ON p.book_id = b.id AND p.chapter_id IS NULL
             WHERE b.source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')
             GROUP BY b.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    if candidates.is_empty() {
        return Ok(());
    }

    let tx = conn.unchecked_transaction()?;
    for (book_id, title, src_type, src_path, created_at, updated_at, orphan_cnt) in candidates {
        tx.execute(
            "UPDATE chapters SET sort_order = sort_order + 1 WHERE book_id = ?1",
            params![book_id],
        )?;
        let cid = Uuid::new_v4().to_string();
        let ch_title = if title.trim().is_empty() { "第 1 话" } else { title.trim() };
        tx.execute(
            "INSERT INTO chapters (id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, ?8)",
            params![cid, book_id, ch_title, src_type, src_path, orphan_cnt, created_at, updated_at],
        )?;
        tx.execute(
            "UPDATE pages SET chapter_id = ?1 WHERE book_id = ?2 AND chapter_id IS NULL",
            params![cid, book_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}
