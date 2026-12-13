use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use crate::db::models_pipeline::PipelineProgressEvent;

/// 流水线阶段进度回调：(step_key, step_status, elapsed_ms, page_id, message)
pub type StepEmitFn = Arc<dyn Fn(&str, &str, Option<u64>, Option<&str>, &str) + Send + Sync>;

tokio::task_local! {
    static STEP_EMIT_CB: StepEmitFn;
}

pub(crate) async fn with_step_emitter<F: Future>(cb: StepEmitFn, fut: F) -> F::Output {
    STEP_EMIT_CB.scope(cb, fut).await
}

pub(crate) fn report_step(
    step_key: &str,
    step_status: &str,
    elapsed_ms: Option<u64>,
    page_id: Option<&str>,
    message: &str,
) {
    let _ = STEP_EMIT_CB.try_with(|cb| cb(step_key, step_status, elapsed_ms, page_id, message));
}

pub(crate) fn elapsed_ms_since(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

pub(crate) fn make_step_event(
    book_id: &str,
    mode: &str,
    page_index: usize,
    total_pages: usize,
    step_key: &str,
    step_status: &str,
    elapsed_ms: Option<u64>,
    page_id: Option<&str>,
    message: &str,
) -> PipelineProgressEvent {
    PipelineProgressEvent {
        book_id: book_id.to_string(),
        page_id: page_id.map(str::to_string),
        page_index,
        total_pages,
        stage: step_key.to_string(),
        message: message.to_string(),
        step_key: Some(step_key.to_string()),
        step_status: Some(step_status.to_string()),
        step_elapsed_ms: elapsed_ms,
        mode: Some(mode.to_string()),
    }
}

pub(crate) fn mode_label(staggered: bool, only_branch: Option<crate::pipeline::page_stages::OnlyBranch>) -> &'static str {
    use crate::pipeline::page_stages::OnlyBranch;
    if staggered {
        return "staggered";
    }
    match only_branch {
        None => "full",
        Some(OnlyBranch::Detect) => "detect",
        Some(OnlyBranch::OcrTranslate) => "ocr_translate",
        Some(OnlyBranch::Translate) => "translate",
        Some(OnlyBranch::Inpaint) => "inpaint",
        Some(OnlyBranch::VisualOnly) => "visual",
        Some(OnlyBranch::Retypeset) => "retypeset",
    }
}

pub(crate) async fn run_page_streaming<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<crate::db::DbManager>,
    page: &crate::db::models::PageItem,
    ctx: &[crate::ai::translate::TranslatePageContext],
    cfg: &crate::pipeline::page_runner::PageRunConfig<'_>,
    book_id: &str,
    cur_idx: usize,
    total: usize,
    emit: &mut F,
) -> crate::error::AppResult<Vec<String>> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let bid = book_id.to_string();
    let emitter: StepEmitFn = Arc::new(move |k, st, ms, pid, msg| {
        let _ = tx.send(make_step_event(&bid, "staggered", cur_idx, total, k, st, ms, pid, msg));
    });
    let fut = with_step_emitter(emitter, Box::pin(crate::pipeline::page_runner::run_single_page(db, page, ctx, cfg)));
    tokio::pin!(fut);
    let res = loop {
        tokio::select! {
            r = &mut fut => break r,
            Some(ev) = rx.recv() => emit(ev),
        }
    };
    while let Ok(ev) = rx.try_recv() { emit(ev); }
    res
}
