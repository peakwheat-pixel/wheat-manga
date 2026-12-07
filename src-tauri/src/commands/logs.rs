use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::AppState;

#[tauri::command]
pub async fn get_recent_error_logs(state: State<'_, AppState>, limit: Option<usize>) -> AppResult<String> {
    let logs_dir = state.db.paths().logs_dir.clone();
    let max_lines = limit.unwrap_or(50);
    tauri::async_runtime::spawn_blocking(move || crate::logging::read_recent_error_logs(&logs_dir, max_lines))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn clear_error_logs(state: State<'_, AppState>) -> AppResult<()> {
    let logs_dir = state.db.paths().logs_dir.clone();
    tauri::async_runtime::spawn_blocking(move || crate::logging::clear_logs(&logs_dir))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}
