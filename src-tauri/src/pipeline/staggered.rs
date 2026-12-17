use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use reqwest::Url;
use tauri::{AppHandle, Emitter};

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::translate::is_local_loopback_endpoint;
use crate::ai::vram_reclaim::{
    finalize_book_resources, resolve_loopback_target, unload_loopback_llm,
};
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, PipelineRunSummary};
use crate::db::{repo_books, repo_glossary, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::circuit_breaker::finish_stage_and_message;
use crate::pipeline::orchestrator::{
    resolve_active_models, resolve_detector_conf_threshold, resolve_inpaint_strategy,
    resolve_llm_config, resolve_mask_dilate_offset, select_target_pages, BookPipelineParams,
};
use crate::pipeline::page_runner::{PageRunConfig, TranslationSource};
use crate::pipeline::staggered_visual::run_visual_phases;
use crate::pipeline::translate_batch::{resolve_translation_concurrency, run_translate_queue};

fn resolved_loopback_target(translation: TranslationSource<'_>) -> Option<(String, Option<String>)> {
    let TranslationSource::Resolved(llm, _) = translation else {
        return None;
    };
    if !is_local_loopback_endpoint(&llm.base_url) {
        return None;
    }
    let origin = Url::parse(llm.base_url.trim()).ok()?.origin().ascii_serialization();
    let model = (!llm.model.trim().is_empty()).then(|| llm.model.trim().to_string());
    Some((origin, model))
}

pub(crate) async fn run_staggered_book_pages(
    app: &AppHandle,
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
) -> AppResult<PipelineRunSummary> {
    run_staggered_core(db, hub, registry, cancel_flag, params, None, |ev| {
        let _ = app.emit("pipeline:progress", ev);
    })
    .await
}

pub(crate) async fn run_staggered_core<F>(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
    translation_override: Option<TranslationSource<'_>>,
    mut emit: F,
) -> AppResult<PipelineRunSummary>
where
    F: FnMut(PipelineProgressEvent),
{
    let db_r = db.clone();
    let bid_r = params.book_id.to_string();
    let (book, all_pages, glossary, strategy, (act_det, act_ocr, act_inp), mask_dilate_offset, detector_conf_threshold, concurrency) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let book = repo_books::get_book_summary(&db_r, &bid_r)?
                .ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))?;
            let all_pages = repo_books::list_pages(&db_r, &bid_r)?;
            let raw_glossary = repo_glossary::list_glossary_terms(&db_r, Some(&bid_r))?;
            let strategy = resolve_inpaint_strategy(&db_r)?;
            let act = resolve_active_models(&db_r);
            let dil_off = resolve_mask_dilate_offset(&db_r);
            let det_conf = resolve_detector_conf_threshold(&db_r);
            let conc = resolve_translation_concurrency(&db_r);
            Ok((book, all_pages, filter_confirmed_glossary(&raw_glossary), strategy, act, dil_off, det_conf, conc))
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;

    let (pages, pre_skipped) = select_target_pages(
        &all_pages,
        params.only_page_id,
        params.retry_failed_only,
        params.page_indices,
        None,
    );
    let snapshot;
    let translation = if let Some(source)=translation_override {source} else {
        snapshot=(resolve_llm_config(db,params.provider_id)?,super::region_ops::resolve_template(db,params.template_id)?);
        TranslationSource::Resolved(&snapshot.0,&snapshot.1)
    };
    let client = match translation {
        TranslationSource::Resolved(llm,_)=>crate::security::endpoint::client_for_url(&llm.base_url)?,
        TranslationSource::Stored{..}=>crate::security::endpoint::client()?,
    };
    let cfg = PageRunConfig {
        book: &book,
        registry,
        hub,
        client: &client,
        translation,
        glossary: &glossary,
        strategy,
        mask_dilate_offset,
        detector_conf_threshold,
        retry_only_failed_branch: params.retry_failed_only,
        only_branch: None,
        active_detector: act_det.as_deref(),
        active_ocr: act_ocr.as_deref(),
        active_inpaint: act_inp.as_deref(),
    };

    let total_pages = pages.len();
    let (mut succeeded, mut failed, mut skipped) = (0usize, 0usize, pre_skipped);
    let incremental = params.only_page_id.is_none()
        && params.page_indices.is_none_or(|v| v.is_empty())
        && !params.retry_failed_only;
    // 译文已完成、擦除未完成的页（含 done 但底图缺失）只补跑擦除分支：不重译，也不重跑检测与 OCR。
    // 擦除 skipped 表示本来就没有需要擦的框，属于已完成
    let is_inpaint_only = |p: &PageItem| {
        incremental
            && ((p.status == "done" && p.clean_file_missing)
                || (p.translate_status == "done" && !matches!(p.inpaint_status.as_str(), "done" | "skipped")))
    };
    let is_translate_resume = |p: &PageItem| {
        !p.clean_file_missing
            && matches!(p.inpaint_status.as_str(), "done" | "skipped")
            && p.translate_status != "done"
            && matches!(p.status.as_str(), "inpainted" | "failed")
            && !matches!(p.error_stage.as_deref(), Some("detect" | "ocr"))
    };

    // Step 0：仅当存在需要本机视觉推理的未锁页面时，通知本地回环 LLM 卸载让出显存
    if pages.iter().any(|p| !p.page_locked && !is_translate_resume(p)) && !cancel_flag.load(Ordering::Relaxed) {
        let target = match translation {
            TranslationSource::Resolved(_, _) => resolved_loopback_target(translation),
            TranslationSource::Stored { provider_id, .. } => {
                let (db_o, pid_o) = (db.clone(), provider_id.map(str::to_string));
                tokio::task::spawn_blocking(move || resolve_loopback_target(&db_o, pid_o.as_deref()))
                    .await
                    .ok()
                    .flatten()
            }
        };
        if let Some((ori, model)) = target {
            let _ = unload_loopback_llm(&ori, model.as_deref()).await;
        }
    }

    // Step 1：整卷分阶段视觉与擦除（1A 全卷检测 → 1B 跨页大 Batch OCR → 1C 局部 ROI 擦除，每模型仅加载 1 次）
    let vis_out = run_visual_phases(
        db,
        &pages,
        &cfg,
        params.book_id,
        incremental,
        cancel_flag,
        is_inpaint_only,
        is_translate_resume,
        &mut emit,
    )
    .await?;
    let translate_queue = vis_out.translate_queue;
    let ran_any_visual = vis_out.ran_any_visual;
    succeeded += vis_out.succeeded;
    failed += vis_out.failed;
    skipped += vis_out.skipped;
    let mut canceled = vis_out.canceled;

    if !canceled && cancel_flag.load(Ordering::Relaxed) { canceled = true; }
    let mut ran_any_translate = false;
    let mut halt_reason: Option<String> = None;
    if !canceled && !translate_queue.is_empty() {
        if ran_any_visual || hub.has_loaded_slots() {
            hub.release_all();
            emit(PipelineProgressEvent {
                book_id: params.book_id.to_string(),
                page_id: None,
                page_index: total_pages,
                total_pages,
                stage: "visual".to_string(),
                message: "已释放本机视觉显存，切换至大模型翻译…".to_string(),
                mode: Some("staggered".to_string()),
                ..Default::default()
            });
        }

        let is_full_book = params.only_page_id.is_none() && params.page_indices.is_none_or(|v| v.is_empty());
        let reviewed = if is_full_book {
            Box::pin(crate::pipeline::auto_glossary::run(db, &client, translation, params.book_id,
                "staggered", translate_queue.len(), cancel_flag, &mut emit)).await
        } else { None };
        let tr_cfg = PageRunConfig { glossary: reviewed.as_deref().unwrap_or(cfg.glossary), ..cfg };
        ran_any_translate = true;
        let outcome = run_translate_queue(
            db, &all_pages, &translate_queue, &tr_cfg, params.book_id,
            "staggered", concurrency, cancel_flag, is_translate_resume, &mut emit,
        ).await?;
        succeeded += outcome.succeeded;
        failed += outcome.failed;
        canceled = outcome.canceled;
        halt_reason = outcome.halt_reason;
    }

    finalize_book_resources(
        db,
        hub,
        params.provider_id,
        resolved_loopback_target(translation),
        ran_any_translate,
    )
    .await;

    let (end_stage, end_msg) = finish_stage_and_message(canceled, halt_reason.as_deref(), succeeded, failed, skipped);
    emit(PipelineProgressEvent {
        book_id: params.book_id.to_string(),
        page_id: None,
        page_index: total_pages,
        total_pages,
        stage: end_stage,
        message: end_msg,
        mode: Some("staggered".to_string()),
        ..Default::default()
    });
    Ok(PipelineRunSummary { translation: Default::default(), book_id: params.book_id.to_string(), total_pages, succeeded, failed, skipped, canceled, halt_reason })
}
