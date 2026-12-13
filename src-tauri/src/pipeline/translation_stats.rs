use crate::{db::models_pipeline::PipelineRunSummary, error::AppResult};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub requests: usize,
    pub batches: usize,
    pub reviewed: usize,
    pub review_pending: usize,
    pub locked: usize,
    pub mode: Option<String>,
}

tokio::task_local! { static CURRENT: RefCell<Stats>; }

pub fn record(edit: impl FnOnce(&mut Stats)) {
    let _ = CURRENT.try_with(|cell| edit(&mut cell.borrow_mut()));
}

pub async fn collect(
    run: impl std::future::Future<Output = AppResult<PipelineRunSummary>>,
) -> AppResult<PipelineRunSummary> {
    CURRENT
        .scope(RefCell::new(Stats::default()), async {
            let mut summary = run.await?;
            summary.translation = CURRENT.with(|cell| cell.take());
            Ok(summary)
        })
        .await
}
