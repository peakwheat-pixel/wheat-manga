use std::path::{Component, Path, PathBuf};

use tauri::State;

use crate::db::models::{BookSummary, PageItem, ReadingStateItem};
use crate::db::{repo_books, repo_reading, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::{importer, reveal};
use crate::state::AppState;

fn normalize_import_opts(
    db: &DbManager,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
) -> (String, String) {
    let resolved_sfx = sfx_policy.unwrap_or_else(|| {
        repo_settings::get_all_settings(db)
            .ok()
            .and_then(|map| map.get("default.sfx_policy").and_then(|v| v.as_str()).map(str::to_string))
            .filter(|s| matches!(s.as_str(), "skip" | "translate"))
            .unwrap_or_else(|| "skip".to_string())
    });
    (language_hint.unwrap_or_else(|| "auto".to_string()), resolved_sfx)
}

#[tauri::command]
pub fn list_books(state: State<'_, AppState>) -> AppResult<Vec<BookSummary>> {
    repo_books::list_books(&state.db)
}

#[tauri::command]
pub async fn import_book_folder(
    state: State<'_, AppState>,
    path: String,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
) -> AppResult<BookSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lang, sfx) = normalize_import_opts(&db, language_hint, sfx_policy);
        importer::import_folder(&db, &PathBuf::from(path), lang, sfx)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn import_book_archive(
    state: State<'_, AppState>,
    path: String,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
) -> AppResult<BookSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lang, sfx) = normalize_import_opts(&db, language_hint, sfx_policy);
        importer::import_archive(&db, &PathBuf::from(path), lang, sfx)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn import_book_pdf(
    state: State<'_, AppState>,
    path: String,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
) -> AppResult<BookSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lang, sfx) = normalize_import_opts(&db, language_hint, sfx_policy);
        importer::import_pdf(&db, &PathBuf::from(path), lang, sfx)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn import_book_images(
    state: State<'_, AppState>,
    paths: Vec<String>,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
) -> AppResult<BookSummary> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lang, sfx) = normalize_import_opts(&db, language_hint, sfx_policy);
        let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        importer::import_images(&db, &path_bufs, lang, sfx)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn list_book_pages(state: State<'_, AppState>, book_id: String) -> AppResult<Vec<PageItem>> {
    repo_books::list_pages(&state.db, &book_id)
}

#[tauri::command]
pub fn update_book_options(
    state: State<'_, AppState>,
    book_id: String,
    language_hint: String,
    sfx_policy: String,
) -> AppResult<()> {
    repo_books::update_book_options(&state.db, book_id, language_hint, sfx_policy)
}

#[tauri::command]
pub fn delete_book(state: State<'_, AppState>, book_id: String) -> AppResult<()> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请先取消后再移除书籍".to_string()))?;
    repo_books::delete_book(&state.db, book_id)
}

#[tauri::command]
pub fn get_reading_state(
    state: State<'_, AppState>,
    book_id: String,
) -> AppResult<ReadingStateItem> {
    repo_reading::get_reading_state(&state.db, &book_id)
}

#[tauri::command]
pub fn save_reading_state(
    state: State<'_, AppState>,
    reading_state: ReadingStateItem,
) -> AppResult<()> {
    repo_reading::save_reading_state(&state.db, reading_state)
}

#[tauri::command]
pub fn reveal_book_source(
    state: State<'_, AppState>,
    book_id: String,
    page_id: Option<String>,
) -> AppResult<()> {
    let book = repo_books::get_book_summary(&state.db, &book_id)?
        .ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))?;

    if let Some(pid) = page_id {
        let pages = repo_books::list_pages(&state.db, &book_id)?;
        if let Some(page) = pages.into_iter().find(|p| p.id == pid) {
            if book.source_type == "folder" {
                let mut target = PathBuf::from(&book.source_path);
                for comp in Path::new(&page.rel_path).components() {
                    if let Component::Normal(seg) = comp {
                        target.push(seg);
                    }
                }
                return reveal::reveal_path(&target);
            }
            if book.source_type == "images" {
                return reveal::reveal_path(&PathBuf::from(&page.rel_path));
            }
        }
    }

    if book.source_type == "images" {
        let pages = repo_books::list_pages(&state.db, &book_id)?;
        if let Some(first) = pages.first() {
            return reveal::reveal_path(&PathBuf::from(&first.rel_path));
        }
        return Err(AppError::NotFound("散图集合没有可定位的页面".to_string()));
    }

    reveal::reveal_path(&PathBuf::from(&book.source_path))
}
