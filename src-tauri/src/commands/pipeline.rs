use std::sync::atomic::Ordering;

use reqwest::Client;
use tauri::{AppHandle, State};

use crate::ai::glossary;
use crate::ai::registry::scan_models_dir;
use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::{
    GlossaryTermItem, PipelineRunSummary, RegionItem, SaveGlossaryInput, SavePromptTemplateInput,
};
use crate::db::{repo_glossary, repo_regions};
use crate::error::{AppError, AppResult};
use crate::pipeline::orchestrator::{
    re_inpaint_single_region, resolve_llm_config, retranslate_single_region, run_book_pages,
    BookPipelineParams,
};
use crate::pipeline::page_runner::OnlyBranch;
use crate::state::AppState;

fn snapshot_registry(state: &AppState) -> AppResult<Vec<crate::ai::registry::ModelPluginInfo>> {
    let cur = state
        .model_registry
        .read()
        .map(|g| g.clone())
        .map_err(|_| AppError::Channel("模型注册表锁异常".to_string()))?;
    if !cur.is_empty() {
        return Ok(cur);
    }
    // 后台扫描尚未完成时兜底按需扫描一次，确保启动后立即可用
    let scanned = scan_models_dir(&state.db.paths().models_dir)?;
    if let Ok(mut w) = state.model_registry.write() {
        *w = scanned.clone();
    }
    Ok(scanned)
}

#[tauri::command]
pub fn list_page_regions(state: State<'_, AppState>, page_id: String) -> AppResult<Vec<RegionItem>> {
    repo_regions::list_page_regions(&state.db, &page_id)
}

async fn execute_pipeline_run(
    app: &AppHandle,
    state: &AppState,
    book_id: &str,
    only_page_id: Option<&str>,
    retry_failed_only: bool,
    only_branch: Option<OnlyBranch>,
    template_id: Option<&str>,
    provider_id: Option<&str>,
) -> AppResult<PipelineRunSummary> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("已有流水线任务正在运行，请等待完成或先取消".to_string()))?;
    state.pipeline_cancel.store(false, Ordering::Relaxed);
    let registry = snapshot_registry(state)?;
    run_book_pages(
        app,
        &state.db,
        &state.engine_hub,
        &registry,
        &state.pipeline_cancel,
        BookPipelineParams {
            book_id,
            only_page_id,
            retry_failed_only,
            only_branch,
            template_id,
            provider_id,
        },
    )
    .await
}

#[tauri::command]
pub async fn run_book_pipeline(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    template_id: Option<String>,
    provider_id: Option<String>,
) -> AppResult<PipelineRunSummary> {
    execute_pipeline_run(&app, &state, &book_id, None, false, None, template_id.as_deref(), provider_id.as_deref()).await
}

#[tauri::command]
pub async fn run_page_pipeline(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    page_id: String,
    only_branch: Option<String>,
    template_id: Option<String>,
    provider_id: Option<String>,
) -> AppResult<PipelineRunSummary> {
    let branch = match only_branch.as_deref() {
        None | Some("") => None,
        Some("inpaint") => Some(OnlyBranch::Inpaint),
        Some(other) => return Err(AppError::Validation(format!("无效的分支参数 only_branch: {other}"))),
    };
    execute_pipeline_run(
        &app,
        &state,
        &book_id,
        Some(&page_id),
        false,
        branch,
        template_id.as_deref(),
        provider_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn retry_failed_pages(
    app: AppHandle,
    state: State<'_, AppState>,
    book_id: String,
    template_id: Option<String>,
    provider_id: Option<String>,
) -> AppResult<PipelineRunSummary> {
    execute_pipeline_run(&app, &state, &book_id, None, true, None, template_id.as_deref(), provider_id.as_deref()).await
}

#[tauri::command]
pub fn cancel_pipeline(state: State<'_, AppState>) {
    state.pipeline_cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub async fn re_inpaint_region(state: State<'_, AppState>, region_id: String) -> AppResult<()> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请稍后再执行单框重擦".to_string()))?;
    let registry = snapshot_registry(&state)?;
    re_inpaint_single_region(&state.db, &state.engine_hub, &registry, &region_id).await
}

#[tauri::command]
pub async fn retranslate_region(
    state: State<'_, AppState>,
    region_id: String,
    template_id: Option<String>,
    provider_id: Option<String>,
) -> AppResult<String> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请稍后再执行单框重译".to_string()))?;
    retranslate_single_region(
        &state.db,
        &region_id,
        template_id.as_deref(),
        provider_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn release_vram(state: State<'_, AppState>) -> AppResult<()> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请先停止后再释放显存".to_string()))?;
    let hub = state.engine_hub.clone();
    tauri::async_runtime::spawn_blocking(move || hub.release_vram())
        .await
        .map_err(|e| AppError::Channel(e.to_string()))
}

#[tauri::command]
pub fn list_glossary_terms(
    state: State<'_, AppState>,
    book_id: Option<String>,
) -> AppResult<Vec<GlossaryTermItem>> {
    repo_glossary::list_glossary_terms(&state.db, book_id.as_deref())
}

#[tauri::command]
pub fn upsert_glossary_term(
    state: State<'_, AppState>,
    input: SaveGlossaryInput,
) -> AppResult<GlossaryTermItem> {
    repo_glossary::upsert_glossary_term(&state.db, input)
}

#[tauri::command]
pub fn delete_glossary_term(state: State<'_, AppState>, id: String) -> AppResult<()> {
    repo_glossary::delete_glossary_term(&state.db, id)
}

#[tauri::command]
pub async fn extract_book_glossary(
    state: State<'_, AppState>,
    book_id: String,
    provider_id: Option<String>,
) -> AppResult<Vec<GlossaryTermItem>> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请先停止后再提取术语表".to_string()))?;
    let cfg = resolve_llm_config(&state.db, provider_id.as_deref())?;
    let client = Client::new();
    glossary::extract_book_glossary(&state.db, &client, &cfg, &book_id).await
}

#[tauri::command]
pub fn confirm_book_glossary(state: State<'_, AppState>, book_id: String) -> AppResult<usize> {
    repo_glossary::confirm_book_auto_glossary(&state.db, book_id)
}

#[tauri::command]
pub fn discard_book_glossary(state: State<'_, AppState>, book_id: String) -> AppResult<usize> {
    repo_glossary::discard_book_auto_glossary(&state.db, book_id)
}

#[tauri::command]
pub fn upsert_prompt_template(
    state: State<'_, AppState>,
    input: SavePromptTemplateInput,
) -> AppResult<PromptTemplateItem> {
    repo_glossary::upsert_prompt_template(&state.db, input)
}

#[tauri::command]
pub fn delete_prompt_template(state: State<'_, AppState>, id: String) -> AppResult<()> {
    repo_glossary::delete_prompt_template(&state.db, id)
}
