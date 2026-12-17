use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::models::ReadingStateItem;
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

/// 从 app_settings 读取全局默认阅读方向（未设置时默认左翻 `ltr`），并推导初始布局模式
pub(crate) fn resolve_default_reading_prefs(conn: &rusqlite::Connection) -> (String, String) {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value_json FROM app_settings WHERE key = 'reader.default_direction'",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let dir = raw
        .and_then(|v| serde_json::from_str::<String>(&v).ok())
        .filter(|s| matches!(s.as_str(), "ltr" | "rtl" | "webtoon"))
        .unwrap_or_else(|| "ltr".to_string());
    let layout = if dir == "webtoon" { "strip" } else { "single" }.to_string();
    (dir, layout)
}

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

        Ok(row.unwrap_or_else(|| {
            let (read_direction, layout_mode) = resolve_default_reading_prefs(conn);
            ReadingStateItem {
                book_id: book_id.to_string(),
                current_page_index: 0,
                scroll_offset_y: 0.0,
                read_direction,
                layout_mode,
                bookmarks_json: "[]".to_string(),
                updated_at: Utc::now().to_rfc3339(),
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::settings_validation::save_setting_validated;
    use crate::db::paths::AppPaths;
    use crate::db::repo_books_meta::create_book;

    #[test]
    fn default_reading_direction_is_ltr_and_configurable() {
        let dir = std::env::temp_dir().join(format!("nm_reader_dir_{}", uuid::Uuid::new_v4()));
        let db = DbManager::open(AppPaths::from_root(dir.clone(), false).unwrap()).unwrap();
        let b1 = create_book(&db, "默认左翻测试".into(), "ja".into(), "skip".into(), None, None).unwrap();
        let s1 = get_reading_state(&db, &b1.id).unwrap();
        assert_eq!((s1.read_direction.as_str(), s1.layout_mode.as_str()), ("ltr", "single"));

        assert!(save_setting_validated(&db, "reader.default_direction".into(), serde_json::json!("bad")).is_err());
        save_setting_validated(&db, "reader.default_direction".into(), serde_json::json!("rtl")).unwrap();
        let b2 = create_book(&db, "右开配置测试".into(), "ja".into(), "skip".into(), None, None).unwrap();
        let s2 = get_reading_state(&db, &b2.id).unwrap();
        assert_eq!((s2.read_direction.as_str(), s2.layout_mode.as_str()), ("rtl", "single"));

        save_setting_validated(&db, "reader.default_direction".into(), serde_json::json!("webtoon")).unwrap();
        let b3 = create_book(&db, "条漫配置测试".into(), "ko".into(), "skip".into(), None, None).unwrap();
        let s3 = get_reading_state(&db, &b3.id).unwrap();
        assert_eq!((s3.read_direction.as_str(), s3.layout_mode.as_str()), ("webtoon", "strip"));

        save_setting_validated(&db, "reader.mouse_click_turn".into(), serde_json::json!(false)).unwrap();
        save_setting_validated(&db, "reader.mouse_wheel_turn".into(), serde_json::json!(true)).unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
