//! 翻译接口的 HTTP 发送与错误处理：单次请求、thinking 参数回退、按需拉起重试、响应解析。
//! 从 `translate` 拆出（该文件超过 300 行），职责是一件事——把一次聊天请求发出去并拿回文本。

use reqwest::{Client, StatusCode};
use serde::Deserialize;

use crate::ai::translate::LlmEndpointConfig;
use crate::ai::translate_retry::send_chat_with_retry;
use crate::error::{AppError, AppResult};
use crate::security::credentials::safe_http_error_summary;

#[derive(Deserialize)]
pub(crate) struct ChatResponse {
    choices: Vec<ChatChoice>,
    usage: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ChatChoice {
    finish_reason: Option<String>,
    message: ChatMsg,
}

#[derive(Deserialize)]
struct ChatMsg {
    content: Option<String>,
}

pub(crate) fn with_reasoning_effort(body: &serde_json::Value, effort: &str) -> serde_json::Value {
    let mut cloned = body.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.insert("reasoning_effort".into(), serde_json::json!(effort));
    }
    cloned
}

pub(crate) async fn send_chat_once(
    client: &Client,
    endpoint: &str,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    secrets: &[&str],
) -> AppResult<(StatusCode, Option<u64>, String)> {
    let timeout = std::time::Duration::from_secs(cfg.timeout_secs.clamp(15, 600));
    let mut last_err: Option<reqwest::Error> = None;
    let mut resp_opt = None;
    for attempt in 0..2 {
        if let Some(id) = &cfg.provider_id {
            let key = crate::security::endpoint::provider(id, &cfg.base_url, cfg.mode.vision())?;
            if key != cfg.api_key {
                return Err(AppError::Validation("凭据已变化，请重新开始任务".into()));
            }
        }
        let images = body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["content"].as_array())
            .flatten()
            .filter(|p| p["type"] == "image_url")
            .count();
        crate::logging::log_info(
            "translate",
            "http_attempt",
            &format!("模型请求，图片 {images} 张，连接尝试 {}", attempt + 1),
        );
        let mut req = client.post(endpoint).timeout(timeout).json(body);
        if let Some(key) = cfg.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }
        crate::pipeline::translation_stats::record(|s| s.requests += 1);
        match req.send().await {
            Ok(resp) => {
                resp_opt = Some(resp);
                break;
            }
            Err(e) => {
                let can_retry = attempt == 0 && (e.is_connect() || e.is_request()) && !e.is_timeout();
                last_err = Some(e);
                if can_retry {
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    continue;
                }
                break;
            }
        }
    }
    let resp = match resp_opt {
        Some(r) => r,
        None => {
            let e = last_err.expect("send_chat_once missing error");
            let cause_chain = crate::security::endpoint::reqwest_error_cause_chain(&e, secrets);
            let msg = crate::security::endpoint::describe_reqwest_error(&e, &cfg.base_url, secrets);
            crate::logging::log_error(
                "translate",
                "connect_error",
                &msg,
                serde_json::json!({
                    "model": cfg.model,
                    "base_url": cfg.base_url,
                    "vlm_enabled": cfg.mode.vision(),
                    "cause_chain": cause_chain,
                }),
            );
            return Err(AppError::Channel(format!("翻译请求连接失败: {msg}")));
        }
    };
    let status = resp.status();
    let retry_after_secs = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let bytes =
        crate::ai::http_plugin::read_bounded_bytes(resp, if status.is_success() { 8 * 1024 * 1024 } else { 8192 })
            .await?;
    Ok((status, retry_after_secs, String::from_utf8_lossy(&bytes).into_owned()))
}

/// 发一次聊天请求（含 disable_thinking 的三种参数回退），返回状态码与响应文本
pub(crate) async fn send_chat(
    client: &Client,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
) -> AppResult<(StatusCode, String)> {
    let endpoint = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let should_inject = cfg.disable_thinking && body.as_object().is_some_and(|o| !o.contains_key("reasoning_effort"));
    // 部分本机版本未启用 grammar。拒绝结构化请求时回退标准聊天协议，
    // 保留模型、图片与思考开关，成功或其他状态码均不重复提交。
    let mut fallback;
    let body = if body.get("response_format").is_some() && super::translate_structured::use_schema(cfg) {
        let request = if should_inject { with_reasoning_effort(body, "off") } else { body.clone() };
        let mut result = send_chat_with_retry(client, &endpoint, cfg, &request, &secrets).await?;
        if should_inject && matches!(result.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            result = send_chat_with_retry(client, &endpoint, cfg, &with_reasoning_effort(body, "none"), &secrets).await?;
        }
        if !matches!(result.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            return Ok(result);
        }
        crate::logging::log_info("translate", "format_fallback", "本机拒绝结构化请求，改用兼容格式");
        fallback = body.clone();
        if let Some(obj) = fallback.as_object_mut() { obj.remove("response_format"); }
        &fallback
    } else { body };
    let (status, text) = if should_inject {
        let mut r = send_chat_with_retry(client, &endpoint, cfg, &with_reasoning_effort(body, "off"), &secrets).await?;
        if matches!(r.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            r = send_chat_with_retry(client, &endpoint, cfg, &with_reasoning_effort(body, "none"), &secrets).await?;
        }
        if matches!(r.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            r = send_chat_with_retry(client, &endpoint, cfg, body, &secrets).await?;
        }
        r
    } else {
        send_chat_with_retry(client, &endpoint, cfg, body, &secrets).await?
    };
    Ok((status, text))
}

pub(crate) async fn post_chat_completion(
    client: &Client,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
) -> AppResult<String> {
    post_chat_completion_with_launcher(client, cfg, body, None).await
}

/// 带「按需拉起本机服务」的版本：发请求前确保目标地址在监听，请求因连接失败仍失败时再拉起一次并重试。
/// 具体逻辑在 `llm_autostart::run_with_auto_spawn`；`db` 为 `None` 时与 `post_chat_completion` 完全一致。
pub(crate) async fn post_chat_completion_with_launcher(
    client: &Client,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    db: Option<&crate::db::DbManager>,
) -> AppResult<String> {
    let (status, text) = crate::ai::llm_autostart::run_with_auto_spawn(db, cfg, || async {
        send_chat(client, cfg, body).await
    })
    .await?;
    crate::ai::vram_reclaim::record_local_llm_activity(&cfg.base_url, &cfg.model);
    // 同时刷新「本程序拉起的进程」的活跃时间：闲置结束进程按它判断，翻译过就不算闲置
    if let Ok(url) = reqwest::Url::parse(cfg.base_url.trim()) {
        crate::ai::llm_process::touch_origin(&url.origin().ascii_serialization());
    }
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    if status.as_u16() == 413 || (matches!(status.as_u16(), 400 | 422)
        && ["context_length_exceeded", "context length", "too many tokens", "context window", "上下文长度"]
            .iter().any(|key| text.to_lowercase().contains(key))) {
        return Err(AppError::ContextLimit);
    }
    if !status.is_success() {
        let msg = safe_http_error_summary("翻译接口返回错误", status, &text, &secrets);
        crate::logging::log_error(
            "translate",
            "http_error",
            &msg,
            serde_json::json!({
                "model": cfg.model,
                "base_url": cfg.base_url,
                "status": status.as_u16(),
            }),
        );
        if status == StatusCode::BAD_REQUEST && super::translate_structured::use_schema(cfg)
            && body.get("response_format").is_some()
            && serde_json::from_str::<serde_json::Value>(&text).ok()
                .is_some_and(|v| v["error"]["type"] == "invalid_request_error" || v["error"]["code"] == "invalid_request_error")
        {
            return Err(AppError::LocalInput(msg));
        }
        return Err(AppError::Validation(msg));
    }
    let parsed: ChatResponse = serde_json::from_str(&text).map_err(|_| {
        crate::logging::log_error(
            "translate",
            "bad_response",
            "翻译接口返回了无法解析的 JSON 响应结构",
            serde_json::json!({
                "model": cfg.model,
                "base_url": cfg.base_url,
            }),
        );
        AppError::Channel("翻译接口返回了无法解析的 JSON 响应结构".to_string())
    })?;
    if parsed
        .choices
        .first()
        .and_then(|c| c.finish_reason.as_deref())
        .is_some_and(|r| matches!(r, "length" | "content_filter"))
    {
        return Err(AppError::Validation(
            "模型输出被截断或过滤，请缩小处理范围或调整模型限制".into(),
        ));
    }
    if let Some(tokens) = parsed.usage.as_ref().and_then(|u| u["total_tokens"].as_u64()) {
        crate::logging::log_info("translate", "usage", &format!("模型请求消耗 {tokens} tokens"));
        #[cfg(test)]
        println!("usage {tokens}");
    }
    parsed
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .ok_or_else(|| {
            crate::logging::log_error(
                "translate",
                "empty_choices",
                "翻译接口返回的 choices 为空或缺少 content",
                serde_json::json!({ "model": cfg.model, "base_url": cfg.base_url }),
            );
            AppError::Channel("翻译接口返回的 choices 为空或缺少 content".to_string())
        })
}
