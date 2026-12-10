//! 流水线取消标志的页内传递：编排层用 `with_cancel_flag` 建立作用域，页内各阶段在边界上检查，
//! 翻译请求在途时被取消则直接丢弃。沿用 `step_progress` 的 task-local 方式，不改 `PageRunConfig` 与 `run_single_page` 的签名。

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::error::AppError;

tokio::task_local! {
    /// 当前这次流水线运行的取消标志；作用域之外（单测、单框操作）视为不可取消
    static PIPELINE_CANCEL: Arc<AtomicBool>;
}

const POLL_INTERVAL: Duration = Duration::from_millis(50);

pub(crate) const CANCELED_MSG: &str = "流水线已取消";

/// 因取消而中断本页时向上返回的错误；编排层据此不把这一页记成失败
pub(crate) fn canceled_error() -> AppError {
    AppError::Channel(CANCELED_MSG.into())
}

pub(crate) fn is_cancel_error(err: &AppError) -> bool {
    matches!(err, AppError::Channel(msg) if msg == CANCELED_MSG)
}

/// 在取消标志的作用域内运行单页流水线；`cancel` 为 None 时页内检查一律视为未取消
pub(crate) async fn with_cancel_flag<F: Future>(cancel: Option<Arc<AtomicBool>>, fut: F) -> F::Output {
    match cancel {
        Some(flag) => PIPELINE_CANCEL.scope(flag, fut).await,
        None => fut.await,
    }
}

fn current_flag() -> Option<Arc<AtomicBool>> {
    PIPELINE_CANCEL.try_with(Arc::clone).ok()
}

/// 阶段边界的取消检查：已取消时返回用于中断本页的错误（不写失败状态）
pub(crate) fn check_canceled() -> Option<AppError> {
    current_flag().filter(|flag| flag.load(Ordering::Relaxed)).map(|_| canceled_error())
}

/// 等待取消标志置位；不在作用域内时永不完成
pub(crate) async fn wait_canceled() {
    let flag = match current_flag() {
        Some(flag) => flag,
        None => {
            std::future::pending::<()>().await;
            unreachable!("pending 永不完成")
        }
    };
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}
