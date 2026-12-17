//! 翻译请求的限流与暂态资源退避：对 429 与 502 / 503 / 504 按指数退避重试，
//! 对本机回环服务的暂态资源型 HTTP 500（如 RAM low / OOM / 服务繁忙）做有限次退避重试。
//! 服务端给出 `Retry-After`（秒）时遵循它，但单次等待不超过 `MAX_DELAY`；HTTP-date 形式不解析，按指数退避处理。

use std::time::Duration;

use reqwest::{Client, StatusCode};

use crate::ai::translate::{is_local_loopback_endpoint, LlmEndpointConfig};
use crate::ai::translate_http::send_chat_once;
use crate::error::AppResult;

/// 429 / 502 / 503 / 504 的最多重试次数（不含首次请求）
const MAX_RETRIES: u32 = 3;
/// 本机回环暂态资源 500 的最多重试次数（不含首次请求）
const LOCAL_RESOURCE_MAX_RETRIES: u32 = 2;
const BASE_DELAY: Duration = Duration::from_millis(1000);
const MAX_DELAY: Duration = Duration::from_millis(8000);

pub(crate) fn is_retryable_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    )
}

/// 仅当请求指向本机回环地址且 HTTP 500 正文命中已知可恢复资源关键词时允许短暂重试
pub(crate) fn is_retryable_local_resource_error(base_url: &str, status: StatusCode, raw_body: &str) -> bool {
    if !is_local_loopback_endpoint(base_url) || status != StatusCode::INTERNAL_SERVER_ERROR {
        return false;
    }
    let lower = raw_body.to_ascii_lowercase();
    [
        "ram low",
        "memory pressure",
        "out of memory",
        "cuda out of memory",
        "overloaded",
        "server busy",
        "temporarily unavailable",
        "try again",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

/// 第 `attempt` 次重试（从 0 起）前的等待时长：指数退避，服务端要求等得更久时遵循它，上限 `MAX_DELAY`
pub(crate) fn retry_delay(attempt: u32, retry_after_secs: Option<u64>) -> Duration {
    let backoff = BASE_DELAY.saturating_mul(1u32 << attempt.min(6)).min(MAX_DELAY);
    let requested = Duration::from_secs(retry_after_secs.unwrap_or(0)).min(MAX_DELAY);
    backoff.max(requested)
}

pub(crate) fn local_resource_retry_delay(attempt: u32) -> Duration {
    #[cfg(not(test))]
    {
        Duration::from_millis(2000)
            .saturating_mul(1u32 << attempt.min(3))
            .min(MAX_DELAY)
    }
    #[cfg(test)]
    {
        Duration::from_millis(10).saturating_mul(1u32 << attempt.min(3))
    }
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
        let status_retry = is_retryable_status(status);
        let local_res_retry = !status_retry && is_retryable_local_resource_error(&cfg.base_url, status, &text);
        if !status_retry && !local_res_retry {
            return Ok((status, text));
        }
        let max_retries = if status_retry { MAX_RETRIES } else { LOCAL_RESOURCE_MAX_RETRIES };
        if attempt >= max_retries {
            return Ok((status, text));
        }
        let delay = if status_retry {
            retry_delay(attempt, retry_after)
        } else {
            local_resource_retry_delay(attempt)
        };
        let log_msg = if local_res_retry {
            format!(
                "本机服务资源暂时不足 (HTTP 500)，{}ms 后重试（第 {}/{} 次）",
                delay.as_millis(),
                attempt + 1,
                max_retries
            )
        } else {
            format!(
                "翻译接口返回 {}，{}ms 后重试（第 {}/{} 次）",
                status.as_u16(),
                delay.as_millis(),
                attempt + 1,
                max_retries
            )
        };
        crate::logging::log_info("translate", "http_retry", &log_msg);
        tokio::select! {
            biased;
            _ = crate::pipeline::cancel_scope::wait_canceled() => {
                return Err(crate::pipeline::cancel_scope::canceled_error());
            }
            _ = tokio::time::sleep(delay) => {}
        }
        attempt += 1;
    }
}

const PENALTY_KEYS: &[&str] = &["repetition_penalty", "frequency_penalty", "presence_penalty"];

fn is_bad_request(status: StatusCode) -> bool {
    matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY)
}

fn strip_keys(body: &serde_json::Value, keys: &[&str]) -> Option<serde_json::Value> {
    let obj = body.as_object()?;
    if !keys.iter().any(|k| obj.contains_key(*k)) {
        return None;
    }
    let mut cloned = body.clone();
    if let Some(m) = cloned.as_object_mut() {
        for k in keys {
            m.remove(*k);
        }
    }
    Some(cloned)
}

fn replace_max_tokens_key(body: &serde_json::Value) -> Option<serde_json::Value> {
    let val = body.get("max_tokens")?.clone();
    let mut cloned = body.clone();
    if let Some(m) = cloned.as_object_mut() {
        m.remove("max_tokens");
        m.insert("max_completion_tokens".into(), val);
    }
    Some(cloned)
}

fn mentions_max_tokens(raw_body: &str) -> bool {
    let lower = raw_body.to_ascii_lowercase();
    lower.contains("max_tokens") || lower.contains("max_completion_tokens")
}

/// 在保留核心载荷的前提下，对新增可选参数（惩罚参数、max_tokens）做 400/422 正交兼容回退，
/// 避免误把参数不兼容判定为不支持 response_format 或 reasoning_effort。
pub(crate) async fn send_with_optional_param_fallback(
    client: &Client,
    endpoint: &str,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    secrets: &[&str],
) -> AppResult<(StatusCode, String, serde_json::Value)> {
    let mut effective = body.clone();
    let mut res = send_chat_with_retry(client, endpoint, cfg, &effective, secrets).await?;
    if !is_bad_request(res.0) {
        return Ok((res.0, res.1, effective));
    }
    if let Some(stripped) = strip_keys(&effective, PENALTY_KEYS) {
        crate::logging::log_info("translate", "param_fallback", "接口拒绝重复惩罚参数，剥离后重试");
        effective = stripped;
        res = send_chat_with_retry(client, endpoint, cfg, &effective, secrets).await?;
        if !is_bad_request(res.0) {
            return Ok((res.0, res.1, effective));
        }
    }
    if mentions_max_tokens(&res.1) {
        if let Some(swapped) = replace_max_tokens_key(&effective) {
            crate::logging::log_info("translate", "param_fallback", "接口不接受 max_tokens，改用 max_completion_tokens 重试");
            res = send_chat_with_retry(client, endpoint, cfg, &swapped, secrets).await?;
            if !is_bad_request(res.0) {
                return Ok((res.0, res.1, swapped));
            }
            effective = swapped;
        }
        if let Some(no_cap) = strip_keys(&effective, &["max_tokens", "max_completion_tokens"]) {
            crate::logging::log_info("translate", "param_fallback", "接口拒绝输出长度限制字段，剥离后重试");
            effective = no_cap;
            res = send_chat_with_retry(client, endpoint, cfg, &effective, secrets).await?;
        }
    }
    Ok((res.0, res.1, effective))
}
