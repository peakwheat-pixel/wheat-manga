//! 批处理服务级连续故障熔断器：在翻译服务端持续异常时及时中止后续页，避免整本雪崩标红。

use crate::error::AppError;

pub const CONSECUTIVE_SERVICE_FAILURE_THRESHOLD: usize = 5;

const SERVICE_FAILURE_SIGNALS: &[&str] = &[
    "HTTP 5",
    "HTTP 429",
    "HTTP 401",
    "HTTP 403",
    "本机可用内存不足",
    "显卡显存不足",
    "系统内存不足",
    "本机模型引擎异常",
    "翻译请求连接失败",
    "无法连接到本机服务",
    "本机翻译服务启动失败",
    "server_error",
    "overloaded_error",
    "service_unavailable",
];

/// 判断错误是否属于服务端/连接级故障（与单页漏翻、JSON 解析失败等单页内容错误区分）
pub fn is_service_level_failure(err: &AppError) -> bool {
    match err {
        AppError::Channel(_) => true,
        AppError::Validation(msg) => SERVICE_FAILURE_SIGNALS.iter().any(|sig| msg.contains(sig)),
        _ => false,
    }
}

pub struct ServiceCircuitBreaker {
    threshold: usize,
    consecutive: usize,
}

impl ServiceCircuitBreaker {
    pub fn new(threshold: usize) -> Self {
        Self {
            threshold: threshold.max(1),
            consecutive: 0,
        }
    }

    pub fn default_batch() -> Self {
        Self::new(CONSECUTIVE_SERVICE_FAILURE_THRESHOLD)
    }

    pub fn record_success(&mut self) {
        self.consecutive = 0;
    }

    pub fn record_failure(&mut self, err: &AppError) -> Option<String> {
        if !is_service_level_failure(err) {
            // 非服务级错误说明服务仍在正常响应，重置连续服务故障计数
            self.consecutive = 0;
            return None;
        }
        self.consecutive += 1;
        if self.consecutive < self.threshold {
            return None;
        }
        let reason = format!(
            "翻译服务连续 {} 页异常，已自动暂停批处理（{}）。未处理页面保留原状态，请排查后继续或点击「重试失败页」",
            self.consecutive, err
        );
        crate::logging::log_error(
            "pipeline",
            "circuit_breaker",
            &reason,
            serde_json::json!({ "consecutive": self.consecutive, "threshold": self.threshold }),
        );
        Some(reason)
    }
}

pub fn finish_stage_and_message(
    canceled: bool,
    halt_reason: Option<&str>,
    succeeded: usize,
    failed: usize,
    skipped: usize,
) -> (String, String) {
    if canceled {
        return (
            "canceled".to_string(),
            format!("流水线完成：成功 {succeeded}，失败 {failed}，跳过 {skipped}"),
        );
    }
    if let Some(reason) = halt_reason {
        return (
            "halted".to_string(),
            format!("已自动暂停（成功 {succeeded}，失败 {failed}，跳过 {skipped}）：{reason}"),
        );
    }
    (
        "finished".to_string(),
        format!("流水线完成：成功 {succeeded}，失败 {failed}，跳过 {skipped}"),
    )
}
