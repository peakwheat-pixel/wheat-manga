use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use reqwest::Url;
use tauri::{AppHandle, Emitter};

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::translate::{is_local_loopback_endpoint, TranslatePageContext};
use crate::ai::vram_reclaim::{
    finalize_book_resources, resolve_loopback_target, unload_loopback_llm,
};
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, PipelineRunSummary};
use crate::db::{repo_books, repo_glossary, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::cancel_scope;
use crate::pipeline::orchestrator::{
    resolve_active_models, resolve_detector_conf_threshold, resolve_inpaint_strategy,
    resolve_llm_config, resolve_mask_dilate_offset, seed_window_from_preceding, select_target_pages,
    BookPipelineParams, GLOSSARY_DONE_HINT,
};
use crate::pipeline::page_runner::{OnlyBranch, PageRunConfig, TranslationSource};
use crate::pipeline::step_progress::{elapsed_ms_since, make_step_event, run_page_streaming};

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

/// 错峰两个阶段的逐页进度事件（stage 为 visual / translate）
fn stage_event(book_id: &str, page: &PageItem, stage: &str, message: String, page_index: usize, total_pages: usize) -> PipelineProgressEvent {
    PipelineProgressEvent {
        book_id: book_id.to_string(), page_id: Some(page.id.clone()), page_index, total_pages,
        stage: stage.to_string(), message, mode: Some("staggered".to_string()), ..Default::default()
    }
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
    let pid_r = params.provider_id.map(str::to_string);
    let has_override = translation_override.is_some();
    let (book, all_pages, glossary, strategy, (act_det, act_ocr, act_inp), mask_dilate_offset, detector_conf_threshold, stored_url) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let book = repo_books::get_book_summary(&db_r, &bid_r)?
                .ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))?;
            let all_pages = repo_books::list_pages(&db_r, &bid_r)?;
            let raw_glossary = repo_glossary::list_glossary_terms(&db_r, Some(&bid_r))?;
            let strategy = resolve_inpaint_strategy(&db_r)?;
            let act = resolve_active_models(&db_r);
            let dil_off = resolve_mask_dilate_offset(&db_r);
            let det_conf = resolve_detector_conf_threshold(&db_r);
            let url = (!has_override).then(|| resolve_llm_config(&db_r, pid_r.as_deref()).ok().map(|c| c.base_url)).flatten();
            Ok((book, all_pages, filter_confirmed_glossary(&raw_glossary), strategy, act, dil_off, det_conf, url))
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
    let effective_url = match translation_override {
        Some(TranslationSource::Resolved(llm, _)) => Some(llm.base_url.as_str()),
        _ => stored_url.as_deref(),
    };
    let client = match effective_url {
        Some(url) => crate::security::endpoint::client_for_url(url)?,
        None => crate::security::endpoint::client()?,
    };
    let translation = translation_override.unwrap_or(TranslationSource::Stored {
        provider_id: params.provider_id,
        template_id: params.template_id,
    });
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
    let (mut succeeded, mut failed, mut skipped, mut canceled) = (0usize, 0usize, pre_skipped, false);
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
        incremental
            && !p.clean_file_missing
            && p.inpaint_status == "done"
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

    // Step 1：批量视觉与擦除（仅处理未锁页面；仅缺译文的断点续跑页直接进 Step 3，done && clean_file_missing 仅补擦不入翻）
    let mut translate_queue: Vec<PageItem> = Vec::new();
    let mut ran_any_visual = false;
    for (idx, page) in pages.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        if page.page_locked {
            skipped += 1;
            continue;
        }
        if is_translate_resume(page) {
            translate_queue.push(page.clone());
            continue;
        }
        emit(stage_event(params.book_id, page, "visual", format!("错峰 1/2 · 视觉与擦除 第 {}/{} 页（第 {} 页）", idx + 1, total_pages, page.page_index + 1), idx + 1, total_pages));
        ran_any_visual = true;
        let inpaint_only = is_inpaint_only(page);
        let branch = if inpaint_only { OnlyBranch::Inpaint } else { OnlyBranch::VisualOnly };
        let visual_cfg = PageRunConfig { only_branch: Some(branch), ..cfg };
        let run_page = cancel_scope::with_cancel_flag(Some(cancel_flag.clone()), run_page_streaming(db, page, &[], &visual_cfg, params.book_id, idx + 1, total_pages, &mut emit));
        match run_page.await {
            Ok(_) => {
                if inpaint_only { succeeded += 1; } else { translate_queue.push(page.clone()); }
            }
            Err(e) => {
                // 用户点了停止：这一页是在阶段边界或在途翻译请求上被中断的，不算失败
                if cancel_flag.load(Ordering::Relaxed) { canceled = true; break; }
                crate::logging::log_error("staggered", "visual", &e.to_string(),
                    serde_json::json!({ "book_id": params.book_id, "page_id": page.id, "page_index": page.page_index + 1 }));
                failed += 1;
            }
        }
    }

    if !canceled && cancel_flag.load(Ordering::Relaxed) { canceled = true; }
    let mut ran_any_translate = false;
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
        if is_full_book {
            let t_len = translate_queue.len();
            let g_started = Instant::now();
            let extracted = crate::pipeline::auto_glossary::maybe_auto_extract_book_glossary(
                db, &client, translation, params.book_id,
                || emit(make_step_event(params.book_id, "staggered", 0, t_len, "glossary", "started", None, None, "正在自动提取整卷专有名词术语表…")),
            ).await;
            if extracted.is_some() {
                emit(make_step_event(params.book_id, "staggered", t_len, t_len, "glossary", "done", Some(elapsed_ms_since(g_started)), None, GLOSSARY_DONE_HINT));
            }
        }

        let t_total = translate_queue.len();
        let mut window: VecDeque<TranslatePageContext> = VecDeque::with_capacity(4);
        let mut last_page_idx: Option<i64> = None;
        for (t_idx, page) in translate_queue.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) { canceled = true; break; }
            emit(stage_event(params.book_id, page, "translate", format!("错峰 2/2 · 大模型翻译 第 {}/{} 页（第 {} 页）", t_idx + 1, t_total, page.page_index + 1), t_idx + 1, t_total));
            let is_contiguous = last_page_idx == Some(page.page_index - 1);
            if !is_contiguous || window.is_empty() {
                let (db_w, ap, pid_w) = (db.clone(), all_pages.clone(), page.id.clone());
                window = tokio::task::spawn_blocking(move || seed_window_from_preceding(&db_w, &ap, &pid_w))
                    .await
                    .map_err(|e| AppError::Channel(e.to_string()))?;
            }
            let ctx_slice: Vec<_> = window.iter().cloned().collect();
            let tr_cfg = PageRunConfig { only_branch: Some(OnlyBranch::Translate), ..cfg };
            ran_any_translate = true;
            let run_page = cancel_scope::with_cancel_flag(Some(cancel_flag.clone()), run_page_streaming(db, page, &ctx_slice, &tr_cfg, params.book_id, t_idx + 1, t_total, &mut emit));
            match run_page.await {
                Ok(lines) => {
                    succeeded += 1;
                    last_page_idx = Some(page.page_index);
                    if !lines.is_empty() {
                        if window.len() >= 4 { window.pop_front(); }
                        window.push_back(TranslatePageContext {
                            page_label: format!("第 {} 页", page.page_index + 1),
                            lines,
                        });
                    }
                }
                Err(e) => {
                    if cancel_flag.load(Ordering::Relaxed) { canceled = true; break; }
                    crate::logging::log_error("staggered", "translate", &e.to_string(),
                        serde_json::json!({ "book_id": params.book_id, "page_id": page.id, "page_index": page.page_index + 1 }));
                    failed += 1;
                }
            }
        }
    }

    finalize_book_resources(
        db,
        hub,
        params.provider_id,
        resolved_loopback_target(translation),
        ran_any_translate,
    )
    .await;

    emit(PipelineProgressEvent {
        book_id: params.book_id.to_string(),
        page_id: None,
        page_index: total_pages,
        total_pages,
        stage: if canceled { "canceled" } else { "finished" }.to_string(),
        message: format!("流水线完成：成功 {succeeded}，失败 {failed}，跳过 {skipped}"),
        mode: Some("staggered".to_string()),
        ..Default::default()
    });
    Ok(PipelineRunSummary { book_id: params.book_id.to_string(), total_pages, succeeded, failed, skipped, canceled })
}
