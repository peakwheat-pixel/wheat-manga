//! 术语表匹配与禁翻词后置校验：
//! 1. ASCII 字母数字词项按词边界匹配，避免粘连 OCR 与英文普通词子串误杀；中日韩词项保持子串匹配。
//! 2. 命中禁翻词遗漏时先做一次定向低温补正；补正后仍未包含时保留合法译文并记日志，不再静默清空冒充「漏翻」。

use std::collections::HashMap;

use reqwest::Client;
use serde_json::{json, Value};

use crate::ai::translate::{
    post_chat_completion, LlmEndpointConfig, ParsedTranslation, TranslateBubbleInput,
};
use crate::ai::translate_parse::parse_translation_json_detailed;
use crate::ai::translate_structured;
use crate::db::models_pipeline::GlossaryTermItem;
use crate::error::AppResult;

pub(crate) fn term_eq_ci(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim()) || a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn boundary_ok(h: &str, start: usize, end: usize, need_left: bool, need_right: bool) -> bool {
    let left_ok = !need_left
        || !h[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    let right_ok = !need_right
        || !h[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    left_ok && right_ok
}

/// 大小写不敏感匹配：当词项首/尾为 ASCII 字母或数字时要求对应侧为非 ASCII 字母数字边界，
/// 既兼容 `柳Cherry`、`Ch-CHERRY!`、`太郎さん`，又避免 `YOOCHERRYOKAY` 或 `stony` 误命中 `CHERRY`/`TONY`。
pub(crate) fn term_contains_ci(haystack: &str, needle: &str) -> bool {
    let n = needle.trim().to_lowercase();
    if n.is_empty() {
        return false;
    }
    let h = haystack.to_lowercase();
    let need_left = n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    let need_right = n.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    let step = n.chars().next().map_or(1, char::len_utf8);
    let mut offset = 0;
    while let Some(rel) = h[offset..].find(&n) {
        let start = offset + rel;
        let end = start + n.len();
        if boundary_ok(&h, start, end, need_left, need_right) {
            return true;
        }
        offset = start + step;
    }
    false
}

/// 仅将满足词边界的命中片段替换为空格，避免 `RED CHERRY` 误抹 `BRED CHERRY` 内部。
fn mask_term_ci(haystack_lower: &str, needle: &str) -> Option<String> {
    let n = needle.trim().to_lowercase();
    if n.is_empty() {
        return None;
    }
    let need_left = n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    let need_right = n.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    let step = n.chars().next().map_or(1, char::len_utf8);
    let mut out = String::with_capacity(haystack_lower.len());
    let (mut last, mut offset, mut replaced) = (0, 0, false);
    while let Some(rel) = haystack_lower[offset..].find(&n) {
        let start = offset + rel;
        let end = start + n.len();
        if boundary_ok(haystack_lower, start, end, need_left, need_right) {
            out.push_str(&haystack_lower[last..start]);
            out.push(' ');
            last = end;
            offset = end;
            replaced = true;
        } else {
            offset = start + step;
        }
    }
    if !replaced {
        return None;
    }
    out.push_str(&haystack_lower[last..]);
    Some(out)
}

/// 找出原文中独立出现（且未被更长非禁翻术语覆盖）但译文中未保留的禁翻词列表。
pub(crate) fn violated_dnt_terms<'a>(
    source: &str,
    translated: &str,
    glossary: &'a [GlossaryTermItem],
) -> Vec<&'a str> {
    let mut out = Vec::new();
    for g in glossary.iter().filter(|g| g.is_do_not_translate) {
        let term = g.source_term.trim();
        if term.is_empty()
            || !term_contains_ci(source, term)
            || term_contains_ci(translated, term)
        {
            continue;
        }
        if covered_by_longer_translatable(source, term, glossary) {
            continue;
        }
        out.push(term);
    }
    out
}

fn covered_by_longer_translatable(source: &str, term: &str, glossary: &[GlossaryTermItem]) -> bool {
    let mut masked = source.to_lowercase();
    let mut touched = false;
    for other in glossary.iter().filter(|o| !o.is_do_not_translate) {
        let long = other.source_term.trim();
        if long.len() > term.len()
            && !term_contains_ci(&other.target_term, term)
            && term_contains_ci(long, term)
        {
            if let Some(next) = mask_term_ci(&masked, long) {
                masked = next;
                touched = true;
            }
        }
    }
    touched && !term_contains_ci(&masked, term)
}

fn build_dnt_retry_body(
    base_body: &Value,
    structured: bool,
    retry_targets: &[TranslateBubbleInput],
    reminders: &[String],
) -> Value {
    let mut next = base_body.clone();
    next["temperature"] = json!(0.0);
    let keys = retry_targets
        .iter()
        .map(|b| format!("\"{}\"", b.index))
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = format!(
        "\n【禁翻词补正】以下编号未保留术语表中的禁翻词，请仅重新输出这些编号的 JSON 对象（键恰为 {keys}），在符合语境的前提下尽量原样保留对应词（若明显属于普通词义或图中并不存在该词，则保持准确自然译文）：\n{}",
        reminders.join("\n")
    );
    match &mut next["messages"][1]["content"] {
        Value::String(s) => s.push_str(&suffix),
        Value::Array(parts) => {
            if let Some(Value::String(text)) = parts.iter_mut().find_map(|p| p.get_mut("text")) {
                text.push_str(&suffix);
            }
        }
        _ => {}
    }
    if structured {
        next["response_format"] = translate_structured::response_format(retry_targets);
    }
    next
}

/// 翻译后置术语与禁翻词处理（仅非转写模式调用）：
/// 1. 整框精确命中术语表时直接回填确定译名；
/// 2. 句中禁翻词缺失时定向低温补正一次；校对轮次按词项粒度拦截回退并保底沿用初稿，绝不静默删译文冒充漏翻。
pub(crate) async fn apply_glossary_postcheck(
    client: &Client,
    cfg: &LlmEndpointConfig,
    base_body: &Value,
    structured: bool,
    glossary: &[GlossaryTermItem],
    targets: &[TranslateBubbleInput],
    draft: Option<&HashMap<String, String>>,
    result: &mut ParsedTranslation,
) -> AppResult<()> {
    if glossary.is_empty() {
        return Ok(());
    }
    // (气泡, 本轮待补正禁翻词, 初稿已放行的禁翻词)
    let mut violations: Vec<(&TranslateBubbleInput, Vec<&str>, Vec<&str>)> = Vec::new();
    for b in targets {
        if let Some(term) = glossary
            .iter()
            .find(|g| term_eq_ci(&g.source_term, b.source_text.trim()))
        {
            let value = if term.is_do_not_translate {
                term.source_term.trim()
            } else {
                term.target_term.trim()
            };
            if !value.is_empty() {
                result.translations.insert(b.id.clone(), value.to_string());
                result.missing_indices.retain(|&idx| idx != b.index);
            }
            continue;
        }
        let Some(translated) = result.translations.get(&b.id) else {
            continue;
        };
        let prev_missed = draft
            .and_then(|d| d.get(&b.id))
            .map(|p| violated_dnt_terms(&b.source_text, p, glossary))
            .unwrap_or_default();
        let missed: Vec<&str> = violated_dnt_terms(&b.source_text, translated, glossary)
            .into_iter()
            .filter(|t| !prev_missed.contains(t))
            .collect();
        if !missed.is_empty() {
            violations.push((b, missed, prev_missed));
        }
    }
    if violations.is_empty() {
        return Ok(());
    }
    if let Some(err) = crate::pipeline::cancel_scope::check_canceled() {
        return Err(err);
    }
    let idx_list = violations
        .iter()
        .map(|(b, _, _)| b.index.to_string())
        .collect::<Vec<_>>()
        .join(",");
    crate::logging::log_info(
        "translate",
        "dnt_retry",
        &format!(
            "有 {} 个气泡未保留禁翻词（序号: {}），低温补正一次",
            violations.len(),
            idx_list
        ),
    );
    let retry_targets: Vec<TranslateBubbleInput> =
        violations.iter().map(|(b, _, _)| (*b).clone()).collect();
    let reminders: Vec<String> = violations
        .iter()
        .map(|(b, terms, _)| format!("- [{}] 禁翻词：{}", b.index, terms.join(" / ")))
        .collect();
    let retry_body = build_dnt_retry_body(base_body, structured, &retry_targets, &reminders);
    let retry = match Box::pin(post_chat_completion(client, cfg, &retry_body)).await {
        Ok(text) => parse_translation_json_detailed(&text, &retry_targets).ok(),
        Err(e) if crate::pipeline::cancel_scope::is_cancel_error(&e) => return Err(e),
        Err(_) => None,
    };

    let mut unpreserved = Vec::new();
    let mut review_fallback = Vec::new();
    for (b, _, prev_missed) in &violations {
        let fixed = retry
            .as_ref()
            .and_then(|parsed| parsed.translations.get(&b.id))
            .filter(|t| {
                violated_dnt_terms(&b.source_text, t, glossary)
                    .iter()
                    .all(|term| prev_missed.contains(term))
            });
        if let Some(text) = fixed {
            result.translations.insert(b.id.clone(), text.clone());
            continue;
        }
        if let Some(prev) = draft.and_then(|d| d.get(&b.id)) {
            result.translations.insert(b.id.clone(), prev.clone());
            review_fallback.push(b.index.to_string());
        } else {
            unpreserved.push(b.index.to_string());
        }
    }
    if !review_fallback.is_empty() {
        crate::logging::log_info(
            "translate",
            "dnt_review_fallback",
            &format!(
                "校对轮次未保留禁翻词（序号: {}），已回退保留含禁翻词的初稿",
                review_fallback.join(",")
            ),
        );
    }
    if !unpreserved.is_empty() {
        crate::logging::log_info(
            "translate",
            "dnt_unpreserved",
            &format!(
                "有 {} 个气泡经补正后仍未包含禁翻词（序号: {}），已保留模型译文",
                unpreserved.len(),
                unpreserved.join(",")
            ),
        );
    }
    Ok(())
}
