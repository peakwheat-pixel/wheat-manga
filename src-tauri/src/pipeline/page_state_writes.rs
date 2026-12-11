//! 流水线写库结果的统一记账（N7）。写状态失败不应静默丢弃：页面会停在中间态
//! （`inpaint_status=pending` 之类），用户重试时看不出原因。这里只负责记日志，
//! 不改调用方对失败的处理语义

use crate::error::AppResult;

/// 写失败时记一条带页 id / 阶段 / 错误的日志。`what` 说明是哪种状态没写进去
pub(crate) fn log_write_failure(page_id: &str, stage: &str, what: &str, err: impl std::fmt::Display) {
    crate::logging::log_error(
        "pipeline",
        "state_write",
        what,
        serde_json::json!({ "page_id": page_id, "stage": stage, "error": err.to_string() }),
    );
}

/// 把 `spawn_blocking(...).await` 的结果统一记账：成功返回写入值；
/// 任务异常退出或写入失败都记日志并返回 `None`
pub(crate) fn report_write_outcome<T>(
    page_id: &str,
    stage: &str,
    what: &str,
    res: Result<AppResult<T>, tokio::task::JoinError>,
) -> Option<T> {
    match res {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            log_write_failure(page_id, stage, what, e);
            None
        }
        Err(je) => {
            log_write_failure(page_id, stage, what, format!("写库任务异常退出: {je}"));
            None
        }
    }
}
