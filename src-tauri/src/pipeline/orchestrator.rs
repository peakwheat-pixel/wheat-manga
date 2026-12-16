use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{AppHandle, Emitter};

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::translate::TranslatePageContext;
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, PipelineRunSummary};
use crate::db::repo_regions::list_page_regions;
use crate::db::{repo_books, repo_glossary, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::cancel_scope;
use crate::pipeline::circuit_breaker::{finish_stage_and_message, ServiceCircuitBreaker};
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig, TranslationSource};
use crate::pipeline::step_progress::{make_step_event, mode_label, with_step_emitter, StepEmitFn};
pub use crate::pipeline::region_ops::{
    ocr_single_region, re_inpaint_single_region, resolve_active_models,
    resolve_detector_conf_threshold, resolve_inpaint_strategy, resolve_llm_config,
    resolve_mask_dilate_offset, resolve_template, retranslate_single_region,
};

pub struct BookPipelineParams<'a> {
    pub book_id: &'a str,
    pub only_page_id: Option<&'a str>,
    pub page_indices: Option<&'a [usize]>,
    pub retry_failed_only: bool,
    pub only_branch: Option<OnlyBranch>,
    pub staggered: bool,
    pub template_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
}

/// 筛选需要进入流水线的页面（支持单页、指定页码、分步模式全量覆盖、失败重试与整卷增量）
pub(crate) fn select_target_pages(
    all_pages: &[PageItem],
    only_page_id: Option<&str>,
    retry_failed_only: bool,
    page_indices: Option<&[usize]>,
    only_branch: Option<OnlyBranch>,
) -> (Vec<PageItem>, usize) {
    if let Some(pid) = only_page_id {
        let matched = all_pages.iter().filter(|p| p.id == pid).cloned().collect();
        return (matched, 0);
    }
    if let Some(indices) = page_indices.filter(|v| !v.is_empty()) {
        let wanted: HashSet<usize> = indices.iter().copied().collect();
        let matched = all_pages
            .iter()
            .filter(|p| p.page_index >= 0 && wanted.contains(&(p.page_index as usize)))
            .cloned()
            .collect();
        return (matched, 0);
    }
    if retry_failed_only {
        let targets = all_pages
            .iter()
            .filter(|p| {
                p.status == "failed"
                    || p.translate_status == "failed"
                    || p.inpaint_status == "failed"
                    || p.error_message.as_deref().is_some_and(|m| m.contains("漏翻"))
                    || (!matches!(p.status.as_str(), "pending" | "done")
                        && !(p.status == "inpainted" && p.inpaint_status == "done" && p.translate_status == "pending" && p.error_stage.is_none() && p.error_message.is_none())
                        && (p.translate_status == "pending" || p.inpaint_status == "pending"))
            })
            .cloned()
            .collect();
        return (targets, 0);
    }
    // 显式分步模式（重新排版渲染/仅重译/仅消字/仅检测/OCR+翻译）整卷执行时不跳过 done 页面
    if only_branch.is_some() {
        return (all_pages.to_vec(), 0);
    }
    // 整卷批翻默认走增量语义：跳过已完成且底图未缺失的页，防止覆盖人工结果与重复算力浪费
    let mut targets = Vec::new();
    let mut pre_skipped = 0usize;
    for p in all_pages {
        if p.status == "done" && !p.clean_file_missing {
            pre_skipped += 1;
        } else {
            targets.push(p.clone());
        }
    }
    (targets, pre_skipped)
}


pub(crate) fn seed_window_from_preceding(
    db: &DbManager,
    all_pages: &[PageItem],
    cur_page_id: &str,
) -> VecDeque<TranslatePageContext> {
    let mut win = VecDeque::with_capacity(4);
    let Some(pos) = all_pages.iter().position(|p| p.id == cur_page_id) else {
        return win;
    };
    for prev in all_pages[pos.saturating_sub(3)..pos].iter() {
        if let Ok(regs) = list_page_regions(db, &prev.id) {
            let lines: Vec<String> = regs.iter().filter_map(super::translation_job::reference).collect();
            if !lines.is_empty() {
                win.push_back(TranslatePageContext {
                    page_label: format!("第 {} 页", prev.page_index + 1),
                    lines,
                });
            }
        }
    }
    win
}

pub async fn run_book_pages(
    app: &AppHandle,
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
) -> AppResult<PipelineRunSummary> {
    if params.staggered {
        return Box::pin(crate::pipeline::staggered::run_staggered_book_pages(
            app, db, hub, registry, cancel_flag, params,
        )).await;
    }
    let snapshot = if matches!(params.only_branch,Some(OnlyBranch::Inpaint|OnlyBranch::Detect|OnlyBranch::Retypeset|OnlyBranch::VisualOnly)) {
        None
    } else { Some((resolve_llm_config(db,params.provider_id)?,resolve_template(db,params.template_id)?)) };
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
            let conc = crate::pipeline::translate_batch::resolve_translation_concurrency(&db_r);
            Ok((book, all_pages, filter_confirmed_glossary(&raw_glossary), strategy, act, dil_off, det_conf, conc))
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    let (pages, pre_skipped) = select_target_pages(
        &all_pages,
        params.only_page_id,
        params.retry_failed_only,
        params.page_indices,
        params.only_branch,
    );
    let client = match snapshot.as_ref().map(|(c,_)|c.base_url.as_str()) {
        Some(url) => crate::security::endpoint::client_for_url(url)?,
        None => crate::security::endpoint::client()?,
    };
    let mode_str = mode_label(false, params.only_branch);

    let cfg = PageRunConfig {
        book: &book,
        registry,
        hub,
        client: &client,
        translation: snapshot.as_ref().map(|(l,t)|TranslationSource::Resolved(l,t)).unwrap_or(TranslationSource::Stored { provider_id: params.provider_id, template_id: params.template_id }),
        glossary: &glossary,
        strategy,
        mask_dilate_offset,
        detector_conf_threshold,
        retry_only_failed_branch: params.retry_failed_only,
        only_branch: params.only_branch,
        active_detector: act_det.as_deref(),
        active_ocr: act_ocr.as_deref(),
        active_inpaint: act_inp.as_deref(),
    };

    let total_pages = pages.len();
    let (mut succeeded, mut failed, mut skipped, mut canceled) = (0usize, 0usize, pre_skipped, false);
    let mut ran_any_translate = false;
    let mut halt_reason: Option<String> = None;
    let mut breaker = ServiceCircuitBreaker::default_batch();
    let mut window: VecDeque<TranslatePageContext> = VecDeque::with_capacity(4);
    let mut last_page_idx: Option<i64> = None;

    if params.only_branch == Some(OnlyBranch::Translate) && concurrency > 1 && pages.len() > 1 {
        let mut queue = Vec::new();
        for p in &pages {
            if p.page_locked { skipped += 1; } else { queue.push(p.clone()); }
        }
        if !queue.is_empty() {
            ran_any_translate = true;
            let outcome = crate::pipeline::translate_batch::run_translate_queue(
                db, &all_pages, &queue, &cfg, params.book_id, mode_str, concurrency, cancel_flag, |_| false,
                &mut |ev| { let _ = app.emit("pipeline:progress", ev); },
            ).await?;
            (succeeded, failed, canceled, halt_reason) = (outcome.succeeded, outcome.failed, outcome.canceled, outcome.halt_reason);
        }
    } else {
    for (idx, page) in pages.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        let _ = app.emit("pipeline:progress", PipelineProgressEvent {
            book_id: params.book_id.to_string(),
            page_id: Some(page.id.clone()),
            page_index: idx + 1,
            total_pages,
            stage: "running".to_string(),
            message: format!("正在处理第 {} 页 ({}/{})", page.page_index + 1, idx + 1, total_pages),
            mode: Some(mode_str.to_string()),
            ..Default::default()
        });
        if page.page_locked {
            skipped += 1;
            continue;
        }
        let is_contiguous = last_page_idx == Some(page.page_index - 1);
        if !is_contiguous || window.is_empty() {
            let db_w = db.clone();
            let ap = all_pages.clone();
            let pid_w = page.id.clone();
            window = tokio::task::spawn_blocking(move || seed_window_from_preceding(&db_w, &ap, &pid_w))
                .await
                .map_err(|e| AppError::Channel(e.to_string()))?;
        }
        // 整卷增量批翻遇到「已完成但底图缓存缺失」的页时仅补跑擦除分支，绝不覆盖译文
        let page_branch = if params.only_page_id.is_none()
            && params.page_indices.is_none_or(|v| v.is_empty())
            && params.only_branch.is_none()
            && !params.retry_failed_only
            && page.status == "done"
            && page.clean_file_missing
        {
            Some(OnlyBranch::Inpaint)
        } else {
            cfg.only_branch
        };
        let auto_resume = page_branch.is_none()
            && matches!(page.status.as_str(),"inpainted"|"failed"|"ocr_done") && !matches!(page.error_stage.as_deref(),Some("detect"|"ocr"));
        let page_cfg = PageRunConfig { only_branch: page_branch, retry_only_failed_branch: auto_resume || params.retry_failed_only, ..cfg };
        if !matches!(page_branch, Some(OnlyBranch::Detect | OnlyBranch::Inpaint | OnlyBranch::VisualOnly | OnlyBranch::Retypeset)) {
            ran_any_translate = true;
        }
        let ctx_slice: Vec<_> = window.iter().cloned().collect();
        let app_c = app.clone();
        let bid_c = params.book_id.to_string();
        let cur_idx = idx + 1;
        let emitter: StepEmitFn = Arc::new(move |step_key, step_status, elapsed_ms, page_id, message| {
            let _ = app_c.emit("pipeline:progress", make_step_event(&bid_c, mode_str, cur_idx, total_pages, step_key, step_status, elapsed_ms, page_id, message));
        });
        let run_page = cancel_scope::with_cancel_flag(
            Some(cancel_flag.clone()),
            Box::pin(run_single_page(db, page, &ctx_slice, &page_cfg)),
        );
        match with_step_emitter(emitter, run_page).await {
            Ok(lines) => {
                breaker.record_success();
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
                // 用户点了停止：这一页是在阶段边界或在途翻译请求上被中断的，不算失败
                if cancel_flag.load(Ordering::Relaxed) { canceled = true; break; }
                crate::logging::log_error("orchestrator", "page_failed", &e.to_string(),
                    serde_json::json!({ "book_id": params.book_id, "page_id": page.id, "page_index": page.page_index + 1 }));
                failed += 1;
                if let Some(reason) = breaker.record_failure(&e) { halt_reason = Some(reason); break; }
            }
        }
    }
    }

    let is_full_book = params.only_page_id.is_none() && params.page_indices.is_none_or(|v| v.is_empty());
    if is_full_book && !canceled && halt_reason.is_none() && ran_any_translate {
        Box::pin(crate::pipeline::auto_glossary::run(db, &client, cfg.translation, params.book_id,
            mode_str, total_pages, cancel_flag, |ev| { let _ = app.emit("pipeline:progress", ev); })).await;
        canceled = cancel_flag.load(Ordering::Relaxed);
    }

    crate::ai::vram_reclaim::finalize_book_resources(db, hub, params.provider_id, None, ran_any_translate).await;

    let (end_stage, end_msg) = finish_stage_and_message(canceled, halt_reason.as_deref(), succeeded, failed, skipped);
    let _ = app.emit("pipeline:progress", PipelineProgressEvent {
        book_id: params.book_id.to_string(), page_id: None, page_index: total_pages, total_pages,
        stage: end_stage, message: end_msg, mode: Some(mode_str.to_string()), ..Default::default()
    });
    Ok(PipelineRunSummary { translation: Default::default(), book_id: params.book_id.to_string(), total_pages, succeeded, failed, skipped, canceled, halt_reason })
}
