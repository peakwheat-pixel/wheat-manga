use std::collections::HashMap;
use std::time::Duration;

use base64::Engine as _;
use image::{imageops::FilterType, RgbImage};
use reqwest::{Client, StatusCode};
use serde::Deserialize;

use crate::ai::translate_retry::send_chat_with_retry;
use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::GlossaryTermItem;
use crate::error::{AppError, AppResult};
use crate::security::credentials::{safe_http_error_summary, sanitize_remote_error};

pub use crate::ai::translate_parse::{
    parse_translation_json, parse_translation_json_detailed, ParsedTranslation,
};
pub(crate) use crate::ai::translate_parse::{strip_json_fence, strip_think_blocks};

#[derive(Debug, Clone)]
pub struct TranslateBubbleInput {
    pub id: String,
    pub index: usize,
    pub source_text: String,
}

#[derive(Debug, Clone)]
pub struct TranslatePageContext {
    pub page_label: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LlmEndpointConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    /// 开启后把页面缩放后的预览图（长边不超过 1024px 的 JPEG）随翻译请求发给该端点。
    /// 内置预设中云端端点默认关闭，仅用户手动开启时才发送
    pub vlm_enabled: bool,
    pub disable_thinking: bool,
    pub timeout_secs: u64,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMsg,
}

#[derive(Deserialize)]
struct ChatMsg {
    content: Option<String>,
}

/// 调用 OpenAI 兼容端点完成单页上下文翻译（支持 3-5 页滑动窗口 + 术语表 + VLM 看图）
pub async fn translate_page_bubbles(
    client: &Client,
    cfg: &LlmEndpointConfig,
    template: &PromptTemplateItem,
    glossary: &[GlossaryTermItem],
    context_window: &[TranslatePageContext],
    bubbles: &[TranslateBubbleInput],
    page_image_for_vlm: Option<&RgbImage>,
) -> AppResult<ParsedTranslation> {
    if bubbles.is_empty() {
        return Ok(ParsedTranslation {
            translations: HashMap::new(),
            missing_indices: Vec::new(),
        });
    }

    let mut sys_parts = vec![template.system_prompt.clone()];
    if !glossary.is_empty() {
        let mut g_lines = vec!["【术语表与禁翻约束（严格遵守）】".to_string()];
        for g in glossary {
            if g.is_do_not_translate {
                g_lines.push(format!("- [禁翻] {} -> 保持原文 {}", g.source_term, g.source_term));
            } else {
                g_lines.push(format!("- {} => {}", g.source_term, g.target_term));
            }
        }
        sys_parts.push(g_lines.join("\n"));
    }
    sys_parts.push(
        "输出格式要求：严格仅返回一个 JSON 对象，键为序号字符串（如 \"0\", \"1\"），值为对应译文字符串，不要附带任何 Markdown 代码块或解释；译文内部引号请用中文「」或“”，不要在 JSON 字符串内输出未转义的英文双引号 \"。".to_string()
    );

    let mut user_lines = vec![template.user_prompt.clone()];
    if !context_window.is_empty() {
        user_lines.push("\n【前文滑动窗口上下文】".to_string());
        for ctx in context_window {
            user_lines.push(format!("{}:\n{}", ctx.page_label, ctx.lines.join(" / ")));
        }
    }
    user_lines.push("\n【本页待翻译气泡】".to_string());
    for b in bubbles {
        user_lines.push(format!("[{}] {}", b.index, b.source_text));
    }

    let user_msg = if cfg.vlm_enabled {
        if let Some(img) = page_image_for_vlm {
            let b64 = encode_vlm_preview_jpeg(img)?;
            serde_json::json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": user_lines.join("\n") },
                    { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
                ]
            })
        } else {
            serde_json::json!({ "role": "user", "content": user_lines.join("\n") })
        }
    } else {
        serde_json::json!({ "role": "user", "content": user_lines.join("\n") })
    };

    let body = serde_json::json!({
        "model": cfg.model,
        "temperature": 0.3,
        "messages": [
            { "role": "system", "content": sys_parts.join("\n\n") },
            user_msg,
        ],
    });

    let raw_content = post_chat_completion(client, cfg, &body).await?;
    parse_translation_json_detailed(&raw_content, bubbles)
}

pub(crate) fn is_local_loopback_endpoint(base_url: &str) -> bool {
    crate::security::endpoint::is_loopback_url(base_url)
}

pub(crate) fn resolve_disable_thinking(flag: Option<bool>, base_url: &str) -> bool {
    flag.unwrap_or_else(|| is_local_loopback_endpoint(base_url))
}

fn with_reasoning_effort(body: &serde_json::Value, effort: &str) -> serde_json::Value {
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
    let timeout = Duration::from_secs(cfg.timeout_secs.clamp(15, 600));
    let mut last_err: Option<reqwest::Error> = None;
    let mut resp_opt = None;
    for attempt in 0..2 {
        let mut req = client.post(endpoint).timeout(timeout).json(body);
        if let Some(key) = cfg.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
            req = req.bearer_auth(key);
        }
        match req.send().await {
            Ok(resp) => {
                resp_opt = Some(resp);
                break;
            }
            Err(e) => {
                let can_retry = attempt == 0 && (e.is_connect() || e.is_request()) && !e.is_timeout();
                last_err = Some(e);
                if can_retry {
                    tokio::time::sleep(Duration::from_millis(400)).await;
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
                    "vlm_enabled": cfg.vlm_enabled,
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
    let bytes = crate::ai::http_plugin::read_bounded_bytes(resp, if status.is_success() { 8 * 1024 * 1024 } else { 8192 }).await?;
    Ok((status, retry_after_secs, String::from_utf8_lossy(&bytes).into_owned()))
}

/// 发一次聊天请求（含 disable_thinking 的三种参数回退），返回状态码与响应文本
async fn send_chat(client: &Client, cfg: &LlmEndpointConfig, body: &serde_json::Value) -> AppResult<(StatusCode, String)> {
    let endpoint = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let should_inject = cfg.disable_thinking && body.as_object().is_some_and(|o| !o.contains_key("reasoning_effort"));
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
/// 具体逻辑在 `llm_launcher::run_with_auto_spawn`；`db` 为 `None` 时与 `post_chat_completion` 完全一致。
pub(crate) async fn post_chat_completion_with_launcher(
    client: &Client,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    db: Option<&crate::db::DbManager>,
) -> AppResult<String> {
    let (status, text) = crate::ai::llm_autostart::run_with_auto_spawn(db, &cfg.base_url, || async { send_chat(client, cfg, body).await }).await?;
    crate::ai::vram_reclaim::record_local_llm_activity(&cfg.base_url, &cfg.model);
    // 同时刷新「本程序拉起的进程」的活跃时间：闲置结束进程按它判断，翻译过就不算闲置
    if let Ok(url) = reqwest::Url::parse(cfg.base_url.trim()) {
        crate::ai::llm_process::touch_origin(&url.origin().ascii_serialization());
    }
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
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
                "body_preview": sanitize_remote_error(&text, &secrets),
            }),
        );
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
                "body_preview": sanitize_remote_error(&text, &secrets),
            }),
        );
        AppError::Validation("翻译接口返回了无法解析的 JSON 响应结构".to_string())
    })?;
    parsed.choices.into_iter().next().and_then(|c| c.message.content).ok_or_else(|| {
        crate::logging::log_error(
            "translate",
            "empty_content",
            "翻译接口返回内容为空",
            serde_json::json!({
                "model": cfg.model,
                "base_url": cfg.base_url,
                "body_preview": sanitize_remote_error(&text, &secrets),
            }),
        );
        AppError::Validation("翻译接口返回内容为空".to_string())
    })
}

fn encode_vlm_preview_jpeg(img: &RgbImage) -> AppResult<String> {
    let max_dim = 1024_u32;
    let (w, h) = img.dimensions();
    let scaled = if w > max_dim || h > max_dim {
        let ratio = (max_dim as f32 / w.max(h) as f32).min(1.0);
        image::imageops::resize(
            img,
            ((w as f32 * ratio).round() as u32).max(1),
            ((h as f32 * ratio).round() as u32).max(1),
            FilterType::Triangle,
        )
    } else {
        img.clone()
    };
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
    enc.encode(scaled.as_raw(), scaled.width(), scaled.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| AppError::Validation(format!("编码 VLM 预览图失败: {e}")))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(buf))
}
