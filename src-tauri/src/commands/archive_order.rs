use tauri::State;

use crate::error::{AppError, AppResult};
use crate::media::archive_order::{self, ArchiveOrderSection};
use crate::state::AppState;

#[tauri::command]
pub(crate) async fn preview_archive_order(
    state: State<'_, AppState>,
    book_id: String,
) -> AppResult<Vec<ArchiveOrderSection>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || archive_order::preview(&db, &book_id))
        .await
        .map_err(|err| AppError::Channel(err.to_string()))?
}

#[tauri::command]
pub(crate) async fn apply_archive_order(
    state: State<'_, AppState>,
    book_id: String,
    chapter_id: Option<String>,
    token: String,
) -> AppResult<usize> {
    let _guard = state.try_acquire_lock("修正压缩包页序", "修正页序")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        archive_order::apply(&db, book_id, chapter_id, &token)
    })
    .await
    .map_err(|err| AppError::Channel(err.to_string()))?
}
