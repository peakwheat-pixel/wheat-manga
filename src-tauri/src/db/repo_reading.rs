use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::models::ReadingStateItem;
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

pub fn get_reading_state(db: &DbManager, book_id: &str) -> AppResult<ReadingStateItem> {
    db.read(|conn| {
        let row = conn
            .query_row(
                "SELECT book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at
                 FROM reading_state WHERE book_id = ?1",
                params![book_id],
                |r| {
                    Ok(ReadingStateItem {
                        book_id: r.get(0)?,
                        current_page_index: r.get(1)?,
                        scroll_offset_y: r.get(2)?,
                        read_direction: r.get(3)?,
                        layout_mode: r.get(4)?,
                        bookmarks_json: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()?;

        Ok(row.unwrap_or_else(|| ReadingStateItem {
            book_id: book_id.to_string(),
            current_page_index: 0,
            scroll_offset_y: 0.0,
            read_direction: "rtl".to_string(),
            layout_mode: "single".to_string(),
            bookmarks_json: "[]".to_string(),
            updated_at: Utc::now().to_rfc3339(),
        }))
    })
}

pub fn save_reading_state(db: &DbManager, state: ReadingStateItem) -> AppResult<()> {
    if !matches!(state.read_direction.as_str(), "rtl" | "ltr" | "webtoon") {
        return Err(AppError::Validation("不支持的阅读方向枚举".to_string()));
    }
    if !matches!(state.layout_mode.as_str(), "single" | "double" | "strip") {
        return Err(AppError::Validation("不支持的排版布局枚举".to_string()));
    }
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO reading_state (book_id, current_page_index, scroll_offset_y, read_direction, layout_mode, bookmarks_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(book_id) DO UPDATE SET
               current_page_index = excluded.current_page_index,
               scroll_offset_y = excluded.scroll_offset_y,
               read_direction = excluded.read_direction,
               layout_mode = excluded.layout_mode,
               bookmarks_json = excluded.bookmarks_json,
               updated_at = excluded.updated_at",
            params![
                state.book_id,
                state.current_page_index,
                state.scroll_offset_y,
                state.read_direction,
                state.layout_mode,
                state.bookmarks_json,
                now
            ],
        )?;
        Ok(())
    })
}
