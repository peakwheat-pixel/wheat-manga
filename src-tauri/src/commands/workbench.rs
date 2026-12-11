use tauri::State;

use crate::db::models::PageItem;
use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::{
    CreateIssueMarkerInput, CreateRegionInput, IssueMarkerItem, MergeRegionsInput, UpdateIssueMarkerInput,
    UpdateRegionInput,
};
use crate::db::{repo_issues, repo_workbench, repo_workbench_sync};
use crate::error::{AppError, AppResult};
use crate::state::{AppState, PipelineLockGuard};

fn ensure_pipeline_idle<'a>(state: &'a AppState) -> AppResult<PipelineLockGuard<'a>> {
    state.try_acquire_lock("精修写入", "编辑")
}

#[tauri::command]
pub fn create_region(state: State<'_, AppState>, input: CreateRegionInput) -> AppResult<RegionItem> {
    let _guard = ensure_pipeline_idle(&state)?;
    repo_workbench::create_region(&state.db, input)
}

#[tauri::command]
pub async fn update_region(state: State<'_, AppState>, input: UpdateRegionInput) -> AppResult<RegionItem> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ensure_pipeline_idle(&state)?;
        repo_workbench::update_region(&state.db, input)
    })
    .await
    .map_err(|err| AppError::Channel(err.to_string()))?
}

#[tauri::command]
pub fn delete_regions(
    state: State<'_, AppState>,
    page_id: String,
    region_ids: Vec<String>,
) -> AppResult<Vec<RegionItem>> {
    let _guard = ensure_pipeline_idle(&state)?;
    repo_workbench::delete_regions(&state.db, page_id, region_ids)
}

#[tauri::command]
pub fn merge_regions(state: State<'_, AppState>, input: MergeRegionsInput) -> AppResult<Vec<RegionItem>> {
    let _guard = ensure_pipeline_idle(&state)?;
    repo_workbench::merge_regions(&state.db, input)
}

#[tauri::command]
pub fn sync_page_regions_snapshot(
    state: State<'_, AppState>,
    page_id: String,
    expected_page_updated_at: String,
    regions: Vec<RegionItem>,
    expected_regions: Vec<RegionItem>,
    issue_links: Vec<repo_workbench_sync::IssueLink>,
    expected_issue_links: Vec<repo_workbench_sync::IssueLink>,
) -> AppResult<Vec<RegionItem>> {
    let _guard = ensure_pipeline_idle(&state)?;
    repo_workbench_sync::sync_checked(
        &state.db,
        page_id,
        expected_page_updated_at,
        regions,
        Some(repo_workbench_sync::SnapshotGuard {
            expected_regions,
            links: issue_links,
            expected_links: expected_issue_links,
        }),
    )
}

#[tauri::command]
pub fn set_page_locked(state: State<'_, AppState>, page_id: String, locked: bool) -> AppResult<PageItem> {
    let _guard = ensure_pipeline_idle(&state)?;
    repo_workbench_sync::set_page_locked(&state.db, page_id, locked)
}

#[tauri::command]
pub fn list_issue_markers(
    state: State<'_, AppState>,
    book_id: String,
    page_id: Option<String>,
    state_filter: Option<String>,
) -> AppResult<Vec<IssueMarkerItem>> {
    repo_issues::list_issue_markers(&state.db, &book_id, page_id.as_deref(), state_filter.as_deref())
}

#[tauri::command]
pub fn create_issue_marker(
    state: State<'_, AppState>,
    input: CreateIssueMarkerInput,
) -> AppResult<IssueMarkerItem> {
    repo_issues::create_issue_marker(&state.db, input)
}

#[tauri::command]
pub fn update_issue_marker(
    state: State<'_, AppState>,
    input: UpdateIssueMarkerInput,
) -> AppResult<IssueMarkerItem> {
    repo_issues::update_issue_marker(&state.db, input)
}

#[tauri::command]
pub fn delete_issue_marker(state: State<'_, AppState>, id: String) -> AppResult<()> {
    repo_issues::delete_issue_marker(&state.db, id)
}
