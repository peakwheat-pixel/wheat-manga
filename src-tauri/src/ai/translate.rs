use std::collections::HashMap;

use base64::Engine as _;
use image::{imageops::FilterType, RgbImage};
use reqwest::Client;

pub(crate) use crate::ai::translate_http::{post_chat_completion, post_chat_completion_with_launcher};
use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::GlossaryTermItem;
use crate::error::{AppError, AppResult};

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
    pub review_translation: bool,
    pub timeout_secs: u64,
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

    let system = sys_parts.join("\n\n");
    let body = serde_json::json!({
        "model": cfg.model,
        "temperature": 0.3,
        "messages": [
            { "role": "system", "content": system },
            user_msg,
        ],
    });

    let raw_content = post_chat_completion(client, cfg, &body).await?;
    let mut draft = parse_translation_json_detailed(&raw_content, bubbles)?;
    if cfg.review_translation {
        proofread_draft(client, cfg, &system, &user_lines, bubbles, &mut draft).await;
    }
    Ok(draft)
}

async fn proofread_draft(
    client: &Client,
    cfg: &LlmEndpointConfig,
    system: &str,
    user_lines: &[String],
    bubbles: &[TranslateBubbleInput],
    draft: &mut ParsedTranslation,
) {
    let candidates: Vec<_> = bubbles.iter().filter_map(|b| {
        let text = draft.translations.get(&b.id)?;
        (!text.contains("【待人工校对】")).then_some((b, text))
    }).collect();
    if candidates.is_empty() { return; }
    let lines: Vec<_> = candidates.iter().map(|(b, text)| {
        serde_json::json!({"index": b.index, "draft": text})
    }).collect();
    let body = serde_json::json!({
        "model": cfg.model,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": format!("{system}\n\n现在进行译文校对。对照原文核查漏译、错译、术语和角色语气。只返回下方给出初稿的序号；已经准确的译文原样保留。") },
            { "role": "user", "content": format!("{}\n\n【待校对初稿】\n{lines}", user_lines.join("\n"), lines = serde_json::Value::Array(lines)) }
        ]
    });
    let inputs: Vec<_> = candidates.into_iter().map(|(b, _)| b.clone()).collect();
    if let Ok(raw) = post_chat_completion(client, cfg, &body).await {
        if let Ok(reviewed) = parse_translation_json_detailed(&raw, &inputs) {
            draft.translations.extend(reviewed.translations);
        }
    }
}

pub(crate) fn is_local_loopback_endpoint(base_url: &str) -> bool {
    crate::security::endpoint::is_loopback_url(base_url)
}

pub(crate) fn resolve_disable_thinking(flag: Option<bool>, base_url: &str) -> bool {
    flag.unwrap_or_else(|| is_local_loopback_endpoint(base_url))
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
