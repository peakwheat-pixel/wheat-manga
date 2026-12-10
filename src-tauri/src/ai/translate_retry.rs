//! 翻译请求的限流退避：对 429 与 502 / 503 / 504 按指数退避重试，重试耗尽后才判失败。
//! 服务端给出 `Retry-After`（秒）时遵循它，但单次等待不超过 `MAX_DELAY`；HTTP-date 形式不解析，按指数退避处理。

use std::time::Duration;

use reqwest::{Client, StatusCode};

use crate::ai::translate::LlmEndpointConfig;
use crate::ai::translate_http::send_chat_once;
use crate::error::AppResult;

/// 429 / 502 / 503 / 504 的最多重试次数（不含首次请求）
const MAX_RETRIES: u32 = 3;
const BASE_DELAY: Duration = Duration::from_millis(1000);
const MAX_DELAY: Duration = Duration::from_millis(8000);

pub(crate) fn is_retryable_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    )
}

/// 第 `attempt` 次重试（从 0 起）前的等待时长：指数退避，服务端要求等得更久时遵循它，上限 `MAX_DELAY`
pub(crate) fn retry_delay(attempt: u32, retry_after_secs: Option<u64>) -> Duration {
    let backoff = BASE_DELAY.saturating_mul(1u32 << attempt.min(6)).min(MAX_DELAY);
    let requested = Duration::from_secs(retry_after_secs.unwrap_or(0)).min(MAX_DELAY);
    backoff.max(requested)
}

pub(crate) async fn send_chat_with_retry(
    client: &Client,
    endpoint: &str,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    secrets: &[&str],
) -> AppResult<(StatusCode, String)> {
    let mut attempt = 0u32;
    loop {
        let (status, retry_after, text) = send_chat_once(client, endpoint, cfg, body, secrets).await?;
        if !is_retryable_status(status) || attempt >= MAX_RETRIES {
            return Ok((status, text));
        }
        let delay = retry_delay(attempt, retry_after);
        crate::logging::log_info(
            "translate",
            "http_retry",
            &format!(
                "翻译接口返回 {}，{}ms 后重试（第 {}/{} 次）",
                status.as_u16(),
                delay.as_millis(),
                attempt + 1,
                MAX_RETRIES
            ),
        );
        tokio::time::sleep(delay).await;
        attempt += 1;
    }
}
