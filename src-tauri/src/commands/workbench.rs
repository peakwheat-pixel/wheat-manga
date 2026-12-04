use tauri::State;

use crate::db::models::PageItem;
use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::{
    CreateIssueMarkerInput, CreateRegionInput, IssueMarkerItem, MergeRegionsInput,
    UpdateIssueMarkerInput, UpdateRegionInput,
};
use crate::db::{repo_issues, repo_workbench};
use crate::error::AppResult;
use crate::state::AppState;

#[tauri::command]
pub fn create_region(state: State<'_, AppState>, input: CreateRegionInput) -> AppResult<RegionItem> {
    repo_workbench::create_region(&state.db, input)
}

#[tauri::command]
pub fn update_region(state: State<'_, AppState>, input: UpdateRegionInput) -> AppResult<RegionItem> {
    repo_workbench::update_region(&state.db, input)
}

#[tauri::command]
pub fn delete_regions(
    state: State<'_, AppState>,
    page_id: String,
    region_ids: Vec<String>,
) -> AppResult<Vec<RegionItem>> {
    repo_workbench::delete_regions(&state.db, page_id, region_ids)
}

#[tauri::command]
pub fn merge_regions(
    state: State<'_, AppState>,
    input: MergeRegionsInput,
) -> AppResult<Vec<RegionItem>> {
    repo_workbench::merge_regions(&state.db, input)
}

#[tauri::command]
pub fn sync_page_regions_snapshot(
    state: State<'_, AppState>,
    page_id: String,
    regions: Vec<RegionItem>,
) -> AppResult<Vec<RegionItem>> {
    repo_workbench::sync_page_regions_snapshot(&state.db, page_id, regions)
}

#[tauri::command]
pub fn set_page_locked(
    state: State<'_, AppState>,
    page_id: String,
    locked: bool,
) -> AppResult<PageItem> {
    repo_workbench::set_page_locked(&state.db, page_id, locked)
}

#[tauri::command]
pub fn list_issue_markers(
    state: State<'_, AppState>,
    book_id: String,
    page_id: Option<String>,
    state_filter: Option<String>,
) -> AppResult<Vec<IssueMarkerItem>> {
    repo_issues::list_issue_markers(
        &state.db,
        &book_id,
        page_id.as_deref(),
        state_filter.as_deref(),
    )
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
