use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::db::models::TagItem;
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

pub fn list_tags(db: &DbManager) -> AppResult<Vec<TagItem>> {
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, color, created_at FROM tags ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagItem {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn upsert_tag(
    db: &DbManager,
    id: Option<String>,
    name: String,
    color: String,
) -> AppResult<TagItem> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() || trimmed.chars().count() > 40 {
        return Err(AppError::Validation("标签名称须为 1~40 个字符".to_string()));
    }
    let clean_color = {
        let c = color.trim();
        if c.is_empty() { "#64748b".to_string() } else { c.to_string() }
    };
    let target_id = id.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| Uuid::new_v4().to_string());
    let ret_id = target_id.clone();

    db.write(move |conn| {
        let conflict: Option<String> = conn
            .query_row(
                "SELECT id FROM tags WHERE lower(name) = lower(?1) AND id <> ?2",
                params![trimmed, target_id],
                |r| r.get(0),
            )
            .optional()?;
        if conflict.is_some() {
            return Err(AppError::Validation(format!("标签「{trimmed}」已存在")));
        }

        let now = Utc::now().to_rfc3339();
        let updated = conn.execute(
            "UPDATE tags SET name = ?1, color = ?2 WHERE id = ?3",
            params![trimmed, clean_color, target_id],
        )?;
        if updated == 0 {
            conn.execute(
                "INSERT INTO tags (id, name, color, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![target_id, trimmed, clean_color, now],
            )?;
        }
        Ok(())
    })?;

    db.read(|conn| {
        conn.query_row(
            "SELECT id, name, color, created_at FROM tags WHERE id = ?1",
            params![ret_id],
            |r| Ok(TagItem { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, created_at: r.get(3)? }),
        )
        .map_err(AppError::from)
    })
}

pub fn delete_tag(db: &DbManager, id: String) -> AppResult<()> {
    db.write(move |conn| {
        let affected = conn.execute("DELETE FROM tags WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(AppError::NotFound("标签不存在".to_string()));
        }
        Ok(())
    })
}

pub(crate) fn set_book_tags_tx(conn: &Connection, book_id: &str, tag_ids: &[String]) -> AppResult<()> {
    conn.execute("DELETE FROM book_tags WHERE book_id = ?1", params![book_id])?;
    let mut stmt = conn.prepare("INSERT OR IGNORE INTO book_tags (book_id, tag_id) VALUES (?1, ?2)")?;
    for tid in tag_ids {
        let t = tid.trim();
        if t.is_empty() { continue; }
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)",
            params![t],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(AppError::NotFound(format!("标签不存在: {t}")));
        }
        stmt.execute(params![book_id, t])?;
    }
    Ok(())
}
