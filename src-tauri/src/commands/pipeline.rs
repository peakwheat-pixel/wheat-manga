use super::provider_store::{ExpectedProvider, verify_selection, retry_inpaint_only};
use std::sync::atomic::Ordering;

use tauri::{AppHandle, State};

use crate::ai::glossary;
use crate::db::models::{PageItem, PromptTemplateItem};
use crate::db::models_pipeline::{
    ApplyTypesetScopeInput, GlossaryTermItem, PipelineRunSummary, RegionItem, SaveGlossaryInput,
    SavePromptTemplateInput, TypesetTargetCount, VramResidencyStatus,
};
use crate::db::{repo_glossary, repo_regions};
use crate::error::{AppError, AppResult};
use crate::pipeline::brush_inpaint::inpaint_clean_brush_sync;
use crate::pipeline::brush_ops::{restore_clean_brush_sync, BrushStrokePoint};
use crate::pipeline::orchestrator::{
    ocr_single_region as run_ocr_single_region, re_inpaint_single_region,
    retranslate_single_region, run_book_pages, BookPipelineParams,
};
use crate::pipeline::page_runner::OnlyBranch;
use crate::state::AppState;

pub(crate) use super::registry_snapshot::snapshot_registry;

#[tauri::command]
pub fn list_page_regions(state: State<'_, AppState>, page_id: String) -> AppResult<Vec<RegionItem>> {
    repo_regions::list_page_regions(&state.db, &page_id)
}

fn parse_pipeline_mode(mode: Option<&str>) -> AppResult<(Option<OnlyBranch>, bool)> {
    if mode.map(str::trim) == Some("staggered") {
        return Ok((None, true));
    }
    Ok((OnlyBranch::parse_mode(mode)?, false))
}

async fn execute_pipeline_run(
    app: &AppHandle,
    state: &AppState,
    book_id: &str,
    only_page_id: Option<&str>,
    page_indices: Option<&[usize]>,
    retry_failed_only: bool,
    only_branch: Option<OnlyBranch>,
    staggered: bool,
    template_id: Option<&str>,
    provider_id: Option<&str>, expected: Option<ExpectedProvider>,
) -> AppResult<PipelineRunSummary> {
    let _guard = state.try_acquire_lock("流水线", "运行流水线")?;
    let only_branch = if retry_failed_only && retry_inpaint_only(&state.db,book_id)? {
        Some(OnlyBranch::Inpaint)
    } else { only_branch };
    if !matches!(only_branch, Some(OnlyBranch::Detect | OnlyBranch::Inpaint | OnlyBranch::Retypeset | OnlyBranch::VisualOnly)) {
        verify_selection(&state.db, provider_id, expected)?;
    }
    state.pipeline_cancel.store(false, Ordering::Relaxed);
    let registry = snapshot_registry(state).await?;
    crate::pipeline::translation_stats::collect(Box::pin(run_book_pages(
        app, &state.db, &state.engine_hub, &registry, &state.pipeline_cancel,
        BookPipelineParams { book_id, only_page_id, page_indices, retry_failed_only, only_branch, staggered, template_id, provider_id },
    ))).await
}

#[tauri::command]
pub async fn run_book_pipeline(
    app: AppHandle, state: State<'_, AppState>, book_id: String,
    template_id: Option<String>, provider_id: Option<String>, expected: Option<ExpectedProvider>, mode: Option<String>, page_indices: Option<Vec<usize>>,
) -> AppResult<PipelineRunSummary> {
    let (branch, staggered) = parse_pipeline_mode(mode.as_deref())?;
    Box::pin(execute_pipeline_run(
        &app, &state, &book_id, None, page_indices.as_deref(), false, branch, staggered,
        template_id.as_deref(), provider_id.as_deref(), expected,
    )).await
}

#[tauri::command]
pub async fn run_page_pipeline(
    app: AppHandle, state: State<'_, AppState>, book_id: String, page_id: String,
    only_branch: Option<String>, template_id: Option<String>, provider_id: Option<String>, expected: Option<ExpectedProvider>,
) -> AppResult<PipelineRunSummary> {
    let (branch, staggered) = parse_pipeline_mode(only_branch.as_deref())?;
    Box::pin(execute_pipeline_run(
        &app, &state, &book_id, Some(&page_id), None, false, branch, staggered,
        template_id.as_deref(), provider_id.as_deref(), expected,
    )).await
}

#[tauri::command]
pub async fn retry_failed_pages(
    app: AppHandle, state: State<'_, AppState>, book_id: String, template_id: Option<String>, provider_id: Option<String>, expected: Option<ExpectedProvider>,
) -> AppResult<PipelineRunSummary> {
    Box::pin(execute_pipeline_run(&app, &state, &book_id, None, None, true, None, false, template_id.as_deref(), provider_id.as_deref(), expected)).await
}

#[tauri::command]
pub fn cancel_pipeline(state: State<'_, AppState>) {
    state.pipeline_cancel.store(true, Ordering::Relaxed);
}

#[tauri::command]
pub async fn re_inpaint_region(
    state: State<'_, AppState>,
    region_id: String,
    engine: Option<String>,
) -> AppResult<()> {
    let _guard = state.try_acquire_lock("单框重擦", "执行单框重擦")?;
    let registry = snapshot_registry(&state).await?;
    re_inpaint_single_region(&state.db, &state.engine_hub, &registry, &region_id, engine.as_deref()).await
}

#[tauri::command]
pub async fn ocr_single_region(
    state: State<'_, AppState>,
    region_id: String,
) -> AppResult<RegionItem> {
    let _guard = state.try_acquire_lock("单框识别", "执行单框 OCR")?;
    let registry = snapshot_registry(&state).await?;
    run_ocr_single_region(&state.db, &state.engine_hub, &registry, &region_id).await
}

#[tauri::command]
pub async fn retranslate_region(
    state: State<'_, AppState>,
    region_id: String,
    template_id: Option<String>,
    provider_id: Option<String>, expected: Option<ExpectedProvider>,
) -> AppResult<String> {
    let _guard = state.try_acquire_lock("单框重译", "执行单框重译")?;
    verify_selection(&state.db, provider_id.as_deref(), expected)?;
    let registry = snapshot_registry(&state).await?;
    retranslate_single_region(
        &state.db,
        &state.engine_hub,
        &registry,
        &region_id,
        template_id.as_deref(),
        provider_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub fn get_vram_status(state: State<'_, AppState>) -> VramResidencyStatus {
    crate::ai::vram_residency::get_vram_residency_status(&state.db, &state.engine_hub)
}

#[tauri::command]
pub async fn apply_typeset_settings(
    state: State<'_, AppState>,
    input: ApplyTypesetScopeInput,
) -> AppResult<usize> {
    let _guard = state.try_acquire_lock("应用排版设置", "批量排版")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, updated) = crate::pipeline::retypeset::apply_typeset_to_scope(
            &db,
            &input.book_id,
            input.page_id.as_deref(),
            input.override_manual,
        )?;
        Ok(updated)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn count_typeset_targets(state: State<'_, AppState>, input: ApplyTypesetScopeInput) -> AppResult<TypesetTargetCount> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::pipeline::retypeset::count_typeset_to_scope(&db, &input.book_id, input.page_id.as_deref(), input.override_manual)
            .map(|(pages, regions)| TypesetTargetCount { pages, regions })
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn release_vram(state: State<'_, AppState>, provider_id: Option<String>) -> AppResult<String> {
    let _guard = state.try_acquire_lock("显存释放", "释放显存")?;
    let (hub, db) = (state.engine_hub.clone(), state.db.clone());
    let target = tauri::async_runtime::spawn_blocking(move || {
        hub.release_vram();
        crate::ai::vram_reclaim::shrink_host_memory(Some(&db));
        crate::ai::vram_reclaim::resolve_loopback_target(&db, provider_id.as_deref())
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?;
    if let Some((origin, model)) = target {
        return Ok(crate::ai::vram_reclaim::unload_loopback_llm(&origin, model.as_deref()).await.describe());
    }
    Ok("已释放本机视觉显存与内存缓存".to_string())
}

#[tauri::command]
pub async fn restore_clean_brush(
    state: State<'_, AppState>,
    page_id: String,
    strokes: Vec<BrushStrokePoint>,
    radius_norm: f32,
) -> AppResult<PageItem> {
    let _guard = state.try_acquire_lock("还原笔刷", "执行擦除还原")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || restore_clean_brush_sync(&db, &page_id, &strokes, radius_norm))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn inpaint_clean_brush(
    state: State<'_, AppState>,
    page_id: String,
    strokes: Vec<BrushStrokePoint>,
    radius_norm: f32,
) -> AppResult<PageItem> {
    let _guard = state.try_acquire_lock("涂抹重擦", "执行局部重擦")?;
    let registry = snapshot_registry(&state).await?;
    let db = state.db.clone();
    let hub = state.engine_hub.clone();
    tauri::async_runtime::spawn_blocking(move || {
        inpaint_clean_brush_sync(&db, &hub, &registry, &page_id, &strokes, radius_norm)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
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
    let _guard = state.try_acquire_lock("术语提取", "提取术语表")?;
    state.pipeline_cancel.store(false, Ordering::Release);
    let db_r = state.db.clone();
    let pid = provider_id.clone();
    let cfg = tauri::async_runtime::spawn_blocking(move || crate::pipeline::region_ops::resolve_endpoint(&db_r, pid.as_deref(), true))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    let client = crate::security::endpoint::client_for_url(&cfg.base_url)?;
    crate::pipeline::cancel_scope::with_cancel_flag(Some(state.pipeline_cancel.clone()), async {
        tokio::select! {
            _ = crate::pipeline::cancel_scope::wait_canceled() => Err(AppError::Validation("术语提取已取消".into())),
            res = Box::pin(glossary::extract_book_glossary(&state.db, &client, &cfg, &book_id)) => res,
        }
    }).await
}

#[tauri::command]
pub fn cancel_glossary(state: State<'_, AppState>) {
    if let Ok(holder) = state.pipeline_lock_holder.read() {
        if *holder == Some("术语提取") {
            state.pipeline_cancel.store(true, Ordering::Release);
        }
    }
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
