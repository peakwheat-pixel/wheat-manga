//! 原文件重定位与批量迁移根路径命令入口

use tauri::State;

use crate::db::repo_relocate::{
    self, BookSourceHealth, PrefixMigrateBookPreview, RelocateApplyResult, RelocatePreview,
};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

#[tauri::command]
pub async fn inspect_book_sources(
    state: State<'_, AppState>,
    book_id: String,
) -> AppResult<BookSourceHealth> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_relocate::inspect_book_sources(&db, &book_id))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn preview_relocate_source(
    state: State<'_, AppState>,
    book_id: String,
    chapter_id: Option<String>,
    new_path: String,
) -> AppResult<RelocatePreview> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        repo_relocate::preview_relocate_source(&db, &book_id, chapter_id.as_deref(), &new_path)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn apply_relocate_source(
    state: State<'_, AppState>,
    book_id: String,
    chapter_id: Option<String>,
    new_path: String,
) -> AppResult<RelocateApplyResult> {
    let _guard = state.try_acquire_lock("重定位原文件", "重定位原文件")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        repo_relocate::apply_relocate_source(&db, &book_id, chapter_id.as_deref(), &new_path)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn preview_migrate_source_prefix(
    state: State<'_, AppState>,
    old_prefix: String,
    new_prefix: String,
) -> AppResult<Vec<PrefixMigrateBookPreview>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        repo_relocate::preview_migrate_source_prefix(&db, &old_prefix, &new_prefix)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn apply_migrate_source_prefix(
    state: State<'_, AppState>,
    old_prefix: String,
    new_prefix: String,
    book_ids: Vec<String>,
) -> AppResult<RelocateApplyResult> {
    let _guard = state.try_acquire_lock("批量迁移原文件路径", "批量迁移原文件路径")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        repo_relocate::apply_migrate_source_prefix(&db, &old_prefix, &new_prefix, &book_ids)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}
