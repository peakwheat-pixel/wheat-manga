use std::path::{Component, Path, PathBuf};

use tauri::State;

use crate::db::models::{BookSummary, PageItem, ReadingStateItem};
use crate::db::{repo_books, repo_reading, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::{importer, reveal};
use crate::state::AppState;

pub(crate) fn normalize_import_opts(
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
        let book = importer::import_folder(&db, &PathBuf::from(path), lang, sfx)?;
        if book.chapter_count > 1 {
            if let Ok(preview) = crate::media::chapter_batch_scan::preview_organize_book_chapters(&db, book.id.clone()) {
                let items: Vec<_> = preview
                    .into_iter()
                    .map(|p| crate::media::chapter_batch_apply::OrganizeChapterApplyItem {
                        chapter_id: p.chapter_id,
                        title: p.suggested_title,
                    })
                    .collect();
                let _ = crate::media::chapter_batch_apply::apply_organize_book_chapters(&db, book.id.clone(), items, true);
            }
            if let Ok(Some(updated)) = repo_books::get_book_summary(&db, &book.id) {
                return Ok(updated);
            }
        }
        Ok(book)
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
pub async fn delete_book(state: State<'_, AppState>, book_id: String) -> AppResult<()> {
    let _guard = state.try_acquire_lock("删除书籍", "移除书籍")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_books::delete_book(&db, book_id))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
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

fn reveal_by_source(source_type: &str, source_path: &str, rel_path: Option<&str>) -> AppResult<()> {
    match (source_type, rel_path) {
        ("folder", Some(rel)) => {
            let mut target = PathBuf::from(source_path);
            for comp in Path::new(rel).components() {
                if let Component::Normal(seg) = comp {
                    target.push(seg);
                }
            }
            reveal::reveal_path(&target)
        }
        ("images", Some(rel)) => reveal::reveal_path(&PathBuf::from(rel)),
        ("images", None) => Err(AppError::NotFound("散图集合没有可定位的页面".to_string())),
        _ => reveal::reveal_path(&PathBuf::from(source_path)),
    }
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
        let row: Option<(String, String, String)> = state.db.read(|conn| {
            use rusqlite::OptionalExtension;
            conn.query_row(
                "SELECT COALESCE(c.source_type, b.source_type), COALESCE(c.source_path, b.source_path), p.rel_path
                 FROM pages p
                 JOIN books b ON b.id = p.book_id
                 LEFT JOIN chapters c ON c.id = p.chapter_id
                 WHERE p.id = ?1 AND p.book_id = ?2 AND p.is_trashed = 0",
                rusqlite::params![pid, book_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(AppError::from)
        })?;
        if let Some((stype, spath, rel)) = row {
            return reveal_by_source(&stype, &spath, Some(&rel));
        }
    }

    if matches!(book.source_type.as_str(), "collection" | "quick") {
        let chapters = crate::db::repo_chapters::list_book_chapters(&state.db, &book_id)?;
        let Some(first_ch) = chapters.first() else {
            return Err(AppError::NotFound("当前容器书/快速工作区尚未添加任何章节原图".to_string()));
        };
        if first_ch.source_type == "images" {
            let pages = repo_books::list_pages(&state.db, &book_id)?;
            let first_rel = pages.iter().find(|p| p.chapter_id.as_deref() == Some(first_ch.id.as_str())).map(|p| p.rel_path.as_str());
            return reveal_by_source("images", &first_ch.source_path, first_rel);
        }
        return reveal_by_source(&first_ch.source_type, &first_ch.source_path, None);
    }

    if book.source_type == "images" {
        let pages = repo_books::list_pages(&state.db, &book_id)?;
        let first_rel = pages.first().map(|p| p.rel_path.as_str());
        return reveal_by_source("images", &book.source_path, first_rel);
    }

    reveal_by_source(&book.source_type, &book.source_path, None)
}
