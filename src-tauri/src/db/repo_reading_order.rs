use std::collections::HashMap;

use chrono::Utc;
use rusqlite::{params, OptionalExtension, Transaction};

use crate::error::{AppError, AppResult};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct ReadingPage {
    pub id: String,
    pub index: i64,
}

pub(super) fn visible_pages(tx: &Transaction<'_>, book_id: &str) -> AppResult<Vec<ReadingPage>> {
    let mut stmt = tx.prepare(
        "SELECT id, page_index FROM pages WHERE book_id = ?1 AND is_trashed = 0 ORDER BY page_index",
    )?;
    let rows = stmt.query_map([book_id], |row| {
        Ok(ReadingPage {
            id: row.get(0)?,
            index: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn rejected_mapping() -> AppError {
    AppError::Validation("阅读位置或书签无法安全映射，请在阅读器中确认后重试".into())
}

fn has_index_gaps(pages: &[ReadingPage]) -> bool {
    pages
        .iter()
        .enumerate()
        .any(|(i, page)| page.index != i as i64)
}

pub(super) enum OrderChange {
    ArchivePreview,
    Chapters,
}

pub(super) fn remap_reading_state(
    tx: &Transaction<'_>,
    book_id: &str,
    before: &[ReadingPage],
    after: &[ReadingPage],
    change: OrderChange,
) -> AppResult<()> {
    let Some((current, bookmarks, layout)) = tx.query_row(
        "SELECT current_page_index, bookmarks_json, layout_mode FROM reading_state WHERE book_id = ?1",
        [book_id],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
    ).optional()? else { return Ok(()); };

    let is_chapter_change = matches!(change, OrderChange::Chapters);
    // 旧条漫记录的当前位置可能是数据库页号。遇到可见页与页号不一致时无法可靠区分。
    if layout == "strip"
        && !after.is_empty()
        && (has_index_gaps(before) || (is_chapter_change && has_index_gaps(after)))
    {
        if is_chapter_change {
            return Err(AppError::Validation(
                "条漫阅读位置无法安全映射，请切换到单页模式并确认阅读位置后重试章节操作".into(),
            ));
        }
        return Err(rejected_mapping());
    }

    let positions: HashMap<_, _> = after
        .iter()
        .enumerate()
        .map(|(i, page)| (page.id.as_str(), i as i64))
        .collect();
    let remap = |index: i64| {
        usize::try_from(index)
            .ok()
            .and_then(|i| before.get(i))
            .and_then(|page| positions.get(page.id.as_str()).copied())
    };
    let (current, mut bookmarks) = match change {
        OrderChange::ArchivePreview => (
            remap(current).ok_or_else(rejected_mapping)?,
            serde_json::from_str::<Vec<i64>>(&bookmarks)
                .map_err(|_| rejected_mapping())?
                .into_iter()
                .map(|index| remap(index).ok_or_else(rejected_mapping))
                .collect::<AppResult<Vec<_>>>()?,
        ),
        OrderChange::Chapters => (
            // 当前页被删除时，优先保留原顺序中的下一张存量页，再找上一张。
            nearest_survivor(before, &positions, current),
            serde_json::from_str::<Vec<serde_json::Value>>(&bookmarks)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|value| value.as_i64().and_then(remap))
                .collect(),
        ),
    };
    bookmarks.sort_unstable();
    if is_chapter_change {
        bookmarks.dedup();
    }
    tx.execute(
        "UPDATE reading_state SET current_page_index = ?1, bookmarks_json = ?2,
             scroll_offset_y = CASE WHEN layout_mode = 'strip' THEN 0.0 ELSE scroll_offset_y END,
             updated_at = ?3 WHERE book_id = ?4",
        params![
            current,
            serde_json::to_string(&bookmarks)?,
            Utc::now().to_rfc3339(),
            book_id
        ],
    )?;
    Ok(())
}

fn nearest_survivor(before: &[ReadingPage], positions: &HashMap<&str, i64>, current: i64) -> i64 {
    let index = usize::try_from(current.max(0))
        .unwrap_or(usize::MAX)
        .min(before.len().saturating_sub(1));
    before[index..]
        .iter()
        .chain(before[..index].iter().rev())
        .find_map(|page| positions.get(page.id.as_str()).copied())
        .unwrap_or(0)
}
