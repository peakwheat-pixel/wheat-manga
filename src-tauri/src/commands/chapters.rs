use tauri::State;

use crate::commands::books::normalize_import_opts;
use crate::db::models::{BookSummary, ChapterSummary, TagItem};
use crate::db::repo_books_meta::BatchDeleteBooksResult;
use crate::db::{repo_books_meta, repo_chapters, repo_tags};
use crate::error::{AppError, AppResult};
use crate::media::chapter_batch_apply::{
    apply_organize_book_chapters as apply_organize_impl,
    batch_import_chapters_to_book as batch_import_impl, BatchChapterImportItem,
    BatchChapterImportResult, OrganizeChapterApplyItem,
};
use crate::media::chapter_batch_scan::{
    preview_organize_book_chapters as preview_organize_impl,
    scan_chapters_for_book as scan_chapters_impl, BatchChapterCandidate, OrganizeChapterPreview,
};
use crate::media::importer_scan;
use crate::state::AppState;

#[tauri::command]
pub fn create_book(
    state: State<'_, AppState>,
    title: String,
    language_hint: String,
    sfx_policy: String,
    description: Option<String>,
    tag_ids: Option<Vec<String>>,
) -> AppResult<BookSummary> {
    repo_books_meta::create_book(&state.db, title, language_hint, sfx_policy, description, tag_ids)
}

#[tauri::command]
pub fn update_book_meta(
    state: State<'_, AppState>,
    book_id: String,
    title: String,
    language_hint: String,
    sfx_policy: String,
    description: Option<String>,
    tag_ids: Option<Vec<String>>,
    cover_page_id: Option<String>,
) -> AppResult<BookSummary> {
    repo_books_meta::update_book_meta(
        &state.db,
        book_id,
        title,
        language_hint,
        sfx_policy,
        description,
        tag_ids,
        cover_page_id,
    )
}

#[tauri::command]
pub async fn batch_delete_books(
    state: State<'_, AppState>,
    book_ids: Vec<String>,
) -> AppResult<BatchDeleteBooksResult> {
    let _guard = state.try_acquire_lock("批量移除书籍", "移除书籍")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_books_meta::batch_delete_books(&db, book_ids))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))
}

#[tauri::command]
pub fn list_book_chapters(state: State<'_, AppState>, book_id: String) -> AppResult<Vec<ChapterSummary>> {
    repo_chapters::list_book_chapters(&state.db, &book_id)
}

#[tauri::command]
pub async fn import_chapter_to_book(
    state: State<'_, AppState>,
    book_id: String,
    title: String,
    source_type: String,
    paths: Vec<String>,
) -> AppResult<ChapterSummary> {
    let _guard = state.try_acquire_lock("导入章节", "导入章节")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        importer_scan::import_chapter_to_book(&db, book_id, title, source_type, paths)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn rename_chapter(state: State<'_, AppState>, chapter_id: String, title: String) -> AppResult<()> {
    repo_chapters::rename_chapter(&state.db, chapter_id, title)
}

#[tauri::command]
pub fn reorder_chapters(
    state: State<'_, AppState>,
    book_id: String,
    ordered_chapter_ids: Vec<String>,
) -> AppResult<()> {
    let _guard = state.try_acquire_lock("重排章节", "重排章节")?;
    repo_chapters::reorder_chapters(&state.db, book_id, ordered_chapter_ids)
}

#[tauri::command]
pub async fn delete_chapter(state: State<'_, AppState>, chapter_id: String) -> AppResult<()> {
    let _guard = state.try_acquire_lock("删除章节", "删除章节")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_chapters::delete_chapter(&db, chapter_id))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn list_tags(state: State<'_, AppState>) -> AppResult<Vec<TagItem>> {
    repo_tags::list_tags(&state.db)
}

#[tauri::command]
pub fn upsert_tag(
    state: State<'_, AppState>,
    id: Option<String>,
    name: String,
    color: String,
) -> AppResult<TagItem> {
    repo_tags::upsert_tag(&state.db, id, name, color)
}

#[tauri::command]
pub fn delete_tag(state: State<'_, AppState>, id: String) -> AppResult<()> {
    repo_tags::delete_tag(&state.db, id)
}

#[tauri::command]
pub fn get_or_create_quick_workspace(state: State<'_, AppState>) -> AppResult<BookSummary> {
    repo_books_meta::get_or_create_quick_workspace(&state.db)
}

#[tauri::command]
pub async fn reset_quick_workspace(state: State<'_, AppState>) -> AppResult<BookSummary> {
    let _guard = state.try_acquire_lock("清空快速区", "清空快速工作区")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_books_meta::reset_quick_workspace(&db))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn promote_quick_workspace(
    state: State<'_, AppState>,
    title: String,
    language_hint: String,
    sfx_policy: String,
    tag_ids: Vec<String>,
) -> AppResult<BookSummary> {
    let _guard = state.try_acquire_lock("转存到书架", "转存快速工作区")?;
    repo_books_meta::promote_quick_workspace(&state.db, title, language_hint, sfx_policy, tag_ids)
}

#[tauri::command]
pub async fn import_dropped_paths(
    state: State<'_, AppState>,
    paths: Vec<String>,
    language_hint: Option<String>,
    sfx_policy: Option<String>,
    target_book_id: Option<String>,
    chapter_title: Option<String>,
) -> AppResult<BookSummary> {
    let _guard = state.try_acquire_lock("拖拽导入", "拖拽导入")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (lang, sfx) = normalize_import_opts(&db, language_hint, sfx_policy);
        importer_scan::import_dropped_paths(&db, paths, lang, sfx, target_book_id, chapter_title)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn split_folder_chapters(state: State<'_, AppState>, book_id: String) -> AppResult<usize> {
    let _guard = state.try_acquire_lock("目录分章", "按文件夹分章")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || crate::db::folder_chapters::rebuild(&db, book_id))
        .await.map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn scan_chapters_for_book(
    state: State<'_, AppState>,
    book_id: String,
    paths: Vec<String>,
) -> AppResult<Vec<BatchChapterCandidate>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || scan_chapters_impl(&db, book_id, paths))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn batch_import_chapters_to_book(
    state: State<'_, AppState>,
    book_id: String,
    items: Vec<BatchChapterImportItem>,
    auto_sort: bool,
) -> AppResult<BatchChapterImportResult> {
    let _guard = state.try_acquire_lock("批量导入章节", "批量导入章节")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || batch_import_impl(&db, book_id, items, auto_sort))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn preview_organize_book_chapters(
    state: State<'_, AppState>,
    book_id: String,
) -> AppResult<Vec<OrganizeChapterPreview>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || preview_organize_impl(&db, book_id))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn apply_organize_book_chapters(
    state: State<'_, AppState>,
    book_id: String,
    items: Vec<OrganizeChapterApplyItem>,
    reorder: bool,
) -> AppResult<usize> {
    let _guard = state.try_acquire_lock("整理章节命名与排序", "整理章节")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || apply_organize_impl(&db, book_id, items, reorder))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}
