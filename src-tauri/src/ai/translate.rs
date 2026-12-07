use std::collections::HashMap;
use std::time::Duration;

use base64::Engine as _;
use image::{imageops::FilterType, RgbImage};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;

use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::GlossaryTermItem;
use crate::error::{AppError, AppResult};
use crate::security::credentials::{safe_http_error_summary, sanitize_remote_error};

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

#[derive(Debug, Clone)]
pub struct ParsedTranslation {
    pub translations: HashMap<String, String>,
    pub missing_indices: Vec<usize>,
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
        "输出格式要求：严格仅返回一个 JSON 对象，键为序号字符串（如 \"0\", \"1\"），值为对应译文字符串，不要附带任何 Markdown 代码块或解释。".to_string()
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
    Url::parse(base_url.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| matches!(h.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]")))
        .unwrap_or(false)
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

async fn send_chat_once(
    client: &Client,
    endpoint: &str,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
    secrets: &[&str],
) -> AppResult<(StatusCode, String)> {
    let mut req = client.post(endpoint).timeout(Duration::from_secs(cfg.timeout_secs.clamp(15, 600))).json(body);
    if let Some(key) = cfg.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(|e| {
        AppError::Channel(format!("翻译请求连接失败: {}", sanitize_remote_error(&e.without_url().to_string(), secrets)))
    })?;
    let status = resp.status();
    let bytes = crate::ai::http_plugin::read_bounded_bytes(resp, if status.is_success() { 8 * 1024 * 1024 } else { 8192 }).await?;
    Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
}

pub(crate) async fn post_chat_completion(
    client: &Client,
    cfg: &LlmEndpointConfig,
    body: &serde_json::Value,
) -> AppResult<String> {
    let endpoint = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let should_inject = cfg.disable_thinking
        && body.as_object().is_some_and(|o| !o.contains_key("reasoning_effort"));
    let (status, text) = if should_inject {
        let mut res = send_chat_once(client, &endpoint, cfg, &with_reasoning_effort(body, "off"), &secrets).await?;
        if matches!(res.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            res = send_chat_once(client, &endpoint, cfg, &with_reasoning_effort(body, "none"), &secrets).await?;
        }
        if matches!(res.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            res = send_chat_once(client, &endpoint, cfg, body, &secrets).await?;
        }
        res
    } else {
        send_chat_once(client, &endpoint, cfg, body, &secrets).await?
    };
    if !status.is_success() {
        return Err(AppError::Validation(safe_http_error_summary("翻译接口返回错误", status, &text, &secrets)));
    }
    let parsed: ChatResponse = serde_json::from_str(&text)
        .map_err(|_| AppError::Validation("翻译接口返回了无法解析的 JSON 响应结构".to_string()))?;
    parsed.choices.into_iter().next().and_then(|c| c.message.content)
        .ok_or_else(|| AppError::Validation("翻译接口返回内容为空".to_string()))
}

fn value_to_trimmed_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn parse_translation_json(raw: &str, bubbles: &[TranslateBubbleInput]) -> AppResult<HashMap<String, String>> {
    let mut parsed = parse_translation_json_detailed(raw, bubbles)?;
    for b in bubbles {
        parsed.translations.entry(b.id.clone()).or_insert_with(|| b.source_text.clone());
    }
    Ok(parsed.translations)
}

pub fn parse_translation_json_detailed(raw: &str, bubbles: &[TranslateBubbleInput]) -> AppResult<ParsedTranslation> {
    let no_think = strip_think_blocks(raw);
    let cleaned = strip_json_fence(&no_think);
    let map: HashMap<String, serde_json::Value> = serde_json::from_str(cleaned)
        .map_err(|_| AppError::Validation("解析翻译 JSON 失败（响应非合法键值对象）".to_string()))?;
    let mut out = HashMap::new();
    let mut missing_indices = Vec::new();
    let mut matched = 0usize;
    for b in bubbles {
        match map.get(&b.index.to_string()).and_then(value_to_trimmed_string) {
            Some(trimmed) => { matched += 1; out.insert(b.id.clone(), trimmed); }
            None => missing_indices.push(b.index),
        }
    }
    if !bubbles.is_empty() && matched == 0 {
        let miss_str: Vec<String> = missing_indices.iter().map(ToString::to_string).collect();
        return Err(AppError::Validation(format!("模型未返回任何有效译文（序号: {}），请重试", miss_str.join(","))));
    }
    if !missing_indices.is_empty() {
        let miss_str: Vec<String> = missing_indices.iter().map(ToString::to_string).collect();
        eprintln!("[translate] 模型漏翻 {} 个气泡（序号: {}），已保留原文回退", missing_indices.len(), miss_str.join(","));
    }
    Ok(ParsedTranslation { translations: out, missing_indices })
}

pub(crate) fn strip_think_blocks(raw: &str) -> String {
    let mut out = raw.to_string();
    while let Some(start) = out.find("<think>") {
        if let Some(rel_end) = out[start..].find("</think>") {
            out.replace_range(start..start + rel_end + "</think>".len(), "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}

pub(crate) fn strip_json_fence(s: &str) -> &str {
    let mut t = s.trim();
    if let Some(pos) = t.find("```json").or_else(|| t.find("```")) {
        let after = &t[pos + if t[pos..].starts_with("```json") { 7 } else { 3 }..];
        t = after.rfind("```").map_or(after, |end| &after[..end]).trim();
    }
    if t.starts_with('{') || t.starts_with('[') {
        return t;
    }
    match (t.find('{'), t.find('[')) {
        (Some(oi), ai) if ai.is_none_or(|a| oi < a) => t.rfind('}').filter(|&e| e > oi).map_or(t, |e| &t[oi..=e]),
        (_, Some(ai)) => t.rfind(']').filter(|&e| e > ai).map_or(t, |e| &t[ai..=e]),
        _ => t,
    }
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
