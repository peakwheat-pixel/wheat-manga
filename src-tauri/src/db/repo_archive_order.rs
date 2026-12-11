use std::collections::HashMap;

use rusqlite::{params, Connection, Transaction};
use serde::Serialize;

use crate::db::repo_reading_order::{remap_reading_state, OrderChange, ReadingPage};
use crate::db::DbManager;
use crate::error::{AppError, AppResult};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct OrderPage {
    pub id: String,
    pub chapter_id: Option<String>,
    pub chapter_title: Option<String>,
    pub source_type: String,
    pub source_path: String,
    pub index: i64,
    pub rel_path: String,
    pub width: i64,
    pub height: i64,
    pub is_trashed: bool,
}

pub(crate) fn read_order_pages(conn: &Connection, book_id: &str) -> AppResult<Vec<OrderPage>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.chapter_id, c.title, COALESCE(c.source_type, b.source_type),
                COALESCE(c.source_path, b.source_path), p.page_index, p.rel_path,
                p.width, p.height, p.is_trashed
         FROM pages p JOIN books b ON b.id = p.book_id LEFT JOIN chapters c ON c.id = p.chapter_id
         WHERE p.book_id = ?1 ORDER BY p.page_index",
    )?;
    let rows = stmt.query_map([book_id], |row| {
        Ok(OrderPage {
            id: row.get(0)?,
            chapter_id: row.get(1)?,
            chapter_title: row.get(2)?,
            source_type: row.get(3)?,
            source_path: row.get(4)?,
            index: row.get(5)?,
            rel_path: row.get(6)?,
            width: row.get(7)?,
            height: row.get(8)?,
            is_trashed: row.get(9)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn expired_preview() -> AppError {
    AppError::Validation("页序预览已失效，请重新检查压缩包页序".into())
}

pub(crate) fn apply_page_order(
    db: &DbManager,
    book_id: String,
    before: Vec<OrderPage>,
    new_indices: HashMap<String, i64>,
) -> AppResult<usize> {
    db.write(move |conn| {
        let tx = conn.transaction()?;
        if read_order_pages(&tx, &book_id)? != before {
            return Err(expired_preview());
        }

        remap_archive_reading_state(&tx, &book_id, &before, &new_indices)?;
        // 临时页号位于整本书现有页号之后，避开逐行检查的唯一约束。
        let highest = before.last().map_or(0, |page| page.index.max(0));
        let mut update =
            tx.prepare("UPDATE pages SET page_index = ?1 WHERE id = ?2 AND book_id = ?3")?;
        for (index, page_id) in new_indices.keys().enumerate() {
            let parked = highest
                .checked_add(index as i64 + 1)
                .ok_or_else(expired_preview)?;
            update.execute(params![parked, page_id, book_id])?;
        }
        for (page_id, index) in &new_indices {
            update.execute(params![index, page_id, book_id])?;
        }
        drop(update);
        tx.commit()?;
        Ok(new_indices.len())
    })
}

fn remap_archive_reading_state(
    tx: &Transaction<'_>,
    book_id: &str,
    pages: &[OrderPage],
    new_indices: &HashMap<String, i64>,
) -> AppResult<()> {
    let visible: Vec<_> = pages.iter().filter(|page| !page.is_trashed)
        .map(|page| ReadingPage { id: page.id.clone(), index: page.index })
        .collect();
    let mut next = visible.clone();
    next.sort_by_key(|page| new_indices.get(&page.id).copied().unwrap_or(page.index));
    if next == visible {
        return Ok(());
    }
    remap_reading_state(tx, book_id, &visible, &next, OrderChange::ArchivePreview)
}
