//! 翻译队列调度器：支持单页顺序滑动窗口（concurrency=1）与多页同 task 并发池（concurrency=2..=8）。

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::Poll;

use crate::ai::translate::TranslatePageContext;
use crate::db::models::PageItem;
use crate::db::models_pipeline::PipelineProgressEvent;
use crate::db::{repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::cancel_scope;
use crate::pipeline::circuit_breaker::ServiceCircuitBreaker;
use crate::pipeline::orchestrator::seed_window_from_preceding;
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig};
use crate::pipeline::step_progress::{make_step_event, run_page_streaming, with_step_emitter, StepEmitFn};

pub const DEFAULT_TRANSLATION_CONCURRENCY: usize = 2;

pub fn resolve_translation_concurrency(db: &DbManager) -> usize {
    let Ok(settings) = repo_settings::get_all_settings(db) else {
        return DEFAULT_TRANSLATION_CONCURRENCY;
    };
    settings
        .get("translation.concurrency")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(DEFAULT_TRANSLATION_CONCURRENCY)
        .clamp(1, 8)
}

pub struct TranslateBatchOutcome {
    pub succeeded: usize,
    pub failed: usize,
    pub canceled: bool,
    pub halt_reason: Option<String>,
}

fn page_stage_event(
    book_id: &str,
    page: &PageItem,
    mode_name: &str,
    msg: String,
    idx: usize,
    total: usize,
) -> PipelineProgressEvent {
    PipelineProgressEvent {
        book_id: book_id.to_string(),
        page_id: Some(page.id.clone()),
        page_index: idx,
        total_pages: total,
        stage: "translate".to_string(),
        message: msg,
        mode: Some(mode_name.to_string()),
        ..Default::default()
    }
}

/// 执行批量翻译队列：concurrency <= 1 严格顺序推进；> 1 时在当前 task 内最多并发 `concurrency` 页。
pub async fn run_translate_queue<F>(
    db: &Arc<DbManager>,
    all_pages: &[PageItem],
    queue: &[PageItem],
    cfg: &PageRunConfig<'_>,
    book_id: &str,
    mode_name: &str,
    concurrency: usize,
    cancel_flag: &Arc<AtomicBool>,
    is_resume: impl Fn(&PageItem) -> bool,
    emit: &mut F,
) -> AppResult<TranslateBatchOutcome>
where
    F: FnMut(PipelineProgressEvent),
{
    let workers = concurrency.clamp(1, 8);
    if workers <= 1 {
        return run_sequential(db, all_pages, queue, cfg, book_id, mode_name, cancel_flag, is_resume, emit).await;
    }
    run_concurrent(db, all_pages, queue, cfg, book_id, mode_name, workers, cancel_flag, is_resume, emit).await
}

async fn run_sequential<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>,
    all_pages: &[PageItem],
    queue: &[PageItem],
    cfg: &PageRunConfig<'_>,
    book_id: &str,
    mode_name: &str,
    cancel_flag: &Arc<AtomicBool>,
    is_resume: impl Fn(&PageItem) -> bool,
    emit: &mut F,
) -> AppResult<TranslateBatchOutcome> {
    let t_total = queue.len();
    let (mut succeeded, mut failed, mut canceled, mut halt_reason) = (0, 0, false, None);
    let mut breaker = ServiceCircuitBreaker::default_batch();
    let mut window: VecDeque<TranslatePageContext> = VecDeque::with_capacity(4);
    let mut last_page_idx: Option<i64> = None;
    for (t_idx, page) in queue.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        emit(page_stage_event(
            book_id, page, mode_name,
            format!("{} · 大模型翻译 第 {}/{} 页（第 {} 页）", if mode_name == "staggered" { "错峰 2/2" } else { "批量" }, t_idx + 1, t_total, page.page_index + 1),
            t_idx + 1, t_total,
        ));
        if last_page_idx != Some(page.page_index - 1) || window.is_empty() {
            let (db_w, ap, pid_w) = (db.clone(), all_pages.to_vec(), page.id.clone());
            window = tokio::task::spawn_blocking(move || seed_window_from_preceding(&db_w, &ap, &pid_w))
                .await
                .map_err(|e| AppError::Channel(e.to_string()))?;
        }
        let ctx_slice: Vec<_> = window.iter().cloned().collect();
        let tr_cfg = PageRunConfig {
            only_branch: Some(OnlyBranch::Translate),
            retry_only_failed_branch: is_resume(page) || cfg.retry_only_failed_branch,
            ..*cfg
        };
        let fut = cancel_scope::with_cancel_flag(
            Some(cancel_flag.clone()),
            run_page_streaming(db, page, &ctx_slice, &tr_cfg, book_id, t_idx + 1, t_total, emit),
        );
        match fut.await {
            Ok(lines) => {
                breaker.record_success();
                succeeded += 1;
                last_page_idx = Some(page.page_index);
                if !lines.is_empty() {
                    if window.len() >= 4 { window.pop_front(); }
                    window.push_back(TranslatePageContext { page_label: format!("第 {} 页", page.page_index + 1), lines });
                }
            }
            Err(e) => {
                if cancel_flag.load(Ordering::Relaxed) || cancel_scope::is_cancel_error(&e) {
                    canceled = true;
                    break;
                }
                crate::logging::log_error(mode_name, "translate", &e.to_string(),
                    serde_json::json!({ "book_id": book_id, "page_id": page.id, "page_index": page.page_index + 1 }));
                failed += 1;
                if let Some(reason) = breaker.record_failure(&e) {
                    halt_reason = Some(reason);
                    break;
                }
            }
        }
    }
    Ok(TranslateBatchOutcome { succeeded, failed, canceled, halt_reason })
}

async fn run_concurrent<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>,
    all_pages: &[PageItem],
    queue: &[PageItem],
    cfg: &PageRunConfig<'_>,
    book_id: &str,
    mode_name: &str,
    workers: usize,
    cancel_flag: &Arc<AtomicBool>,
    is_resume: impl Fn(&PageItem) -> bool,
    emit: &mut F,
) -> AppResult<TranslateBatchOutcome> {
    let t_total = queue.len();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (mut succeeded, mut failed, mut canceled, mut halt_reason) = (0, 0, false, None);
    let mut breaker = ServiceCircuitBreaker::default_batch();
    type SlotFut<'a> = Pin<Box<dyn Future<Output = (PageItem, AppResult<Vec<String>>)> + Send + 'a>>;
    let mut in_flight: Vec<SlotFut<'_>> = Vec::with_capacity(workers);
    let mut next_idx = 0usize;
    let shared_pages: Arc<Vec<PageItem>> = Arc::new(all_pages.to_vec());

    let run_result = cancel_scope::with_cancel_flag(Some(cancel_flag.clone()), async {
        loop {
            while in_flight.len() < workers && next_idx < t_total && !canceled && halt_reason.is_none() {
                if cancel_flag.load(Ordering::Relaxed) {
                    canceled = true;
                    break;
                }
                let idx = next_idx;
                next_idx += 1;
                let page = queue[idx].clone();
                let tr_cfg = PageRunConfig {
                    only_branch: Some(OnlyBranch::Translate),
                    retry_only_failed_branch: is_resume(&page) || cfg.retry_only_failed_branch,
                    ..*cfg
                };
                emit(page_stage_event(
                    book_id, &page, mode_name,
                    format!("{} · 并发翻译（{workers} 路）第 {}/{} 页（第 {} 页）", if mode_name == "staggered" { "错峰 2/2" } else { "批量" }, idx + 1, t_total, page.page_index + 1),
                    idx + 1, t_total,
                ));
                let (tx_c, bid_c, mode_c) = (tx.clone(), book_id.to_string(), mode_name.to_string());
                let emitter: StepEmitFn = Arc::new(move |k, st, ms, pid, msg| {
                    let _ = tx_c.send(make_step_event(&bid_c, &mode_c, idx + 1, t_total, k, st, ms, pid, msg));
                });
                let (db_c, ap_c) = (db.clone(), Arc::clone(&shared_pages));
                in_flight.push(Box::pin(async move {
                    let pid = page.id.clone();
                    let win = tokio::task::spawn_blocking({
                        let db_w = db_c.clone();
                        move || seed_window_from_preceding(&db_w, &ap_c, &pid)
                    }).await;
                    let res = match win {
                        Ok(w) => {
                            let ctx: Vec<_> = w.into_iter().collect();
                            with_step_emitter(emitter, Box::pin(run_single_page(&db_c, &page, &ctx, &tr_cfg))).await
                        }
                        Err(e) => Err(AppError::Channel(e.to_string())),
                    };
                    (page, res)
                }));
            }
            if canceled || halt_reason.is_some() || in_flight.is_empty() {
                in_flight.clear();
                break;
            }
            let done = std::future::poll_fn(|cx| {
                while let Poll::Ready(Some(ev)) = rx.poll_recv(cx) { emit(ev); }
                for i in 0..in_flight.len() {
                    if let Poll::Ready(out) = in_flight[i].as_mut().poll(cx) {
                        drop(in_flight.swap_remove(i));
                        return Poll::Ready(Some(out));
                    }
                }
                Poll::Pending
            }).await;
            while let Ok(ev) = rx.try_recv() { emit(ev); }
            let Some((page, res)) = done else { break };
            match res {
                Ok(_) => { breaker.record_success(); succeeded += 1; }
                Err(e) => {
                    if cancel_flag.load(Ordering::Relaxed) || cancel_scope::is_cancel_error(&e) {
                        canceled = true;
                        in_flight.clear();
                        break;
                    }
                    crate::logging::log_error(mode_name, "translate", &e.to_string(),
                        serde_json::json!({ "book_id": book_id, "page_id": page.id, "page_index": page.page_index + 1 }));
                    failed += 1;
                    if let Some(reason) = breaker.record_failure(&e) {
                        halt_reason = Some(reason);
                        in_flight.clear();
                        break;
                    }
                }
            }
        }
    });
    run_result.await;
    while let Ok(ev) = rx.try_recv() { emit(ev); }
    Ok(TranslateBatchOutcome { succeeded, failed, canceled, halt_reason })
}
