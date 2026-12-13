use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::ai::translate::TranslateBubbleInput;
use crate::ai::translate_repair::{
    extract_balanced_objects, strip_trailing_commas, try_parse_loose_kv_object,
};
use crate::error::{AppError, AppResult};


#[derive(Debug, Clone, Default)]
pub struct ParsedTranslation {
    pub review_error: Option<String>,
    pub review_missing: Vec<usize>,
    pub translations: HashMap<String, String>,
    pub missing_indices: Vec<usize>,
}

fn value_to_trimmed_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let t = s.trim();
            let lower = t.to_lowercase();
            let invalid = ["<think", "</think", "data:image/", "<analysis>", "【待人工校对】", "```"]
                .iter().any(|marker| lower.contains(marker));
            (!invalid && !matches!(lower.as_str(), "" | "null" | "undefined" | "翻译失败" | "..." | "[error]" | "[未翻译]" | "无法翻译"))
                .then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        // 布尔只可能是模型答非所问（true / false 不是译文），按缺失处理，交给后续修复链
        Value::Bool(_) => None,
        _ => None,
    }
}

#[cfg(test)]
pub fn parse_translation_json(
    raw: &str,
    bubbles: &[TranslateBubbleInput],
) -> AppResult<HashMap<String, String>> {
    let mut parsed = parse_translation_json_detailed(raw, bubbles)?;
    for b in bubbles {
        parsed
            .translations
            .entry(b.id.clone())
            .or_insert_with(|| b.source_text.clone());
    }
    Ok(parsed.translations)
}

fn read_object(s: &str) -> serde_json::Result<HashMap<String, Value>> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = HashMap<String, Value>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("object") }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value,M::Error> {
            let mut out = HashMap::new();
            while let Some((k,v)) = map.next_entry::<String,Value>()? {
                out.entry(k).and_modify(|old| *old=Value::Null).or_insert(v);
            }
            Ok(out)
        }
    }
    let mut de = serde_json::Deserializer::from_str(s);
    let out = serde::Deserializer::deserialize_map(&mut de, Entries)?;
    de.end()?;
    Ok(out)
}

fn try_parse_object_str(candidate: &str) -> Option<HashMap<String, Value>> {
    read_object(candidate)
        .ok()
        .or_else(|| read_object(&strip_trailing_commas(candidate)).ok())
}

fn try_parse_array_to_map(
    candidate: &str,
    bubbles: &[TranslateBubbleInput],
) -> Option<HashMap<String, Value>> {
    if bubbles.is_empty() {
        return None;
    }
    let arr = serde_json::from_str::<Vec<Value>>(candidate)
        .ok()
        .or_else(|| serde_json::from_str::<Vec<Value>>(&strip_trailing_commas(candidate)).ok())?;
    if arr.len() != bubbles.len() {
        return None;
    }
    let mut map = HashMap::with_capacity(arr.len());
    for (b, val) in bubbles.iter().zip(arr.into_iter()) {
        map.insert(b.index.to_string(), val);
    }
    Some(map)
}

/// 解析模型按 `[0] 译文` / `0: 译文` / `0. 译文` 返回的行列表
fn try_parse_numbered_lines(
    text: &str,
    bubbles: &[TranslateBubbleInput],
) -> Option<HashMap<String, Value>> {
    if bubbles.is_empty() {
        return None;
    }
    let valid_indices: HashSet<usize> = bubbles.iter().map(|b| b.index).collect();
    let mut map = HashMap::new();
    for line in text.lines() {
        let t = line.trim();
        let parsed = if let Some(rest) = t.strip_prefix('[') {
            rest.split_once(']').map(|(k, v)| (k.trim(), v.trim()))
        } else if let Some((k, v)) = t.split_once(':').or_else(|| t.split_once('：')).or_else(|| t.split_once(". ")) {
            Some((k.trim(), v.trim()))
        } else {
            None
        };
        if let Some((idx_str, val)) = parsed {
            if let Ok(idx) = idx_str.parse::<usize>() {
                let clean_val = val.trim_start_matches([':', '：', ' ']).trim();
                if valid_indices.contains(&idx) && !clean_val.is_empty() {
                    map.entry(idx.to_string()).and_modify(|v| *v=Value::Null).or_insert(Value::String(clean_val.to_string()));
                }
            }
        }
    }
    (!map.is_empty()).then_some(map)
}

fn parse_with_fallbacks(
    raw: &str,
    no_think: &str,
    cleaned: &str,
    bubbles: &[TranslateBubbleInput],
) -> AppResult<HashMap<String, Value>> {
    if let Ok(map) = read_object(cleaned) {
        return Ok(map);
    }
    if let Ok(map) = read_object(&strip_trailing_commas(cleaned)) {
        crate::logging::log_info("translate_parse", "fallback_ok", "通过去除 JSON 尾逗号成功恢复翻译响应");
        return Ok(map);
    }
    let wanted_keys: HashSet<String> = bubbles.iter().map(|b| b.index.to_string()).collect();
    let mut fallback_any: Option<HashMap<String, Value>> = None;
    for candidate in extract_balanced_objects(no_think).into_iter().rev() {
        if let Some(map) = try_parse_object_str(candidate) {
            if wanted_keys.is_empty() || map.keys().any(|k| wanted_keys.contains(k)) {
                crate::logging::log_info("translate_parse", "fallback_ok", "通过平衡大括号候选提取成功恢复翻译响应");
                return Ok(map);
            }
            if fallback_any.is_none() {
                fallback_any = Some(map);
            }
        }
    }
    if let Some(map) = fallback_any {
        return Ok(map);
    }
    if let Some(map) = try_parse_loose_kv_object(no_think, bubbles) {
        crate::logging::log_info("translate_parse", "fallback_ok", "通过宽松键值引号修复成功恢复翻译响应");
        return Ok(map);
    }
    if let Some(map) = try_parse_array_to_map(cleaned, bubbles) {
        crate::logging::log_info("translate_parse", "fallback_ok", "通过等长 JSON 字符串数组回退成功恢复翻译响应");
        return Ok(map);
    }
    if let Some(map) = try_parse_numbered_lines(no_think, bubbles) {
        crate::logging::log_info("translate_parse", "fallback_ok", "通过编号行列表回退成功恢复翻译响应");
        return Ok(map);
    }
    crate::logging::log_error(
        "translate_parse",
        "parse_json_failed",
        "解析翻译 JSON 失败（响应非合法键值对象）",
        json!({
            "expected_bubbles": bubbles.len(),
            "raw_len": raw.chars().count(),
            "cleaned_len": cleaned.chars().count(),
        }),
    );
    Err(AppError::Validation("解析翻译 JSON 失败（响应非合法键值对象）".to_string()))
}

pub fn parse_translation_json_detailed(
    raw: &str,
    bubbles: &[TranslateBubbleInput],
) -> AppResult<ParsedTranslation> {
    let no_think = strip_think_blocks(raw);
    let cleaned = strip_json_fence(&no_think);
    let map = parse_with_fallbacks(raw, &no_think, cleaned, bubbles)?;
    let extras = map.keys().filter(|k| !bubbles.iter().any(|b|b.index.to_string()==**k)).count();
    if extras>0 {
        crate::logging::log_info("translate_parse","unexpected_indices",&format!("忽略了 {extras} 个无关编号"));
    }
    let mut out = HashMap::new();
    let mut missing_indices = Vec::new();
    let mut matched = 0usize;
    for b in bubbles {
        match map.get(&b.index.to_string()).and_then(value_to_trimmed_string) {
            Some(trimmed) => {
                matched += 1;
                out.insert(b.id.clone(), trimmed);
            }
            None => missing_indices.push(b.index),
        }
    }
    if !bubbles.is_empty() && matched == 0 {
        let miss_str: Vec<String> = missing_indices.iter().map(ToString::to_string).collect();
        let msg = format!("模型未返回任何有效译文（序号: {}），请重试", miss_str.join(","));
        crate::logging::log_error(
            "translate_parse",
            "empty_translation_match",
            &msg,
            // 只记长度：响应里是该页漫画的原文与译文，不落日志
        json!({ "expected_bubbles": bubbles.len(), "raw_len": raw.chars().count() }),
        );
        return Err(AppError::Validation(msg));
    }
    if !missing_indices.is_empty() {
        let miss_str: Vec<String> = missing_indices.iter().map(ToString::to_string).collect();
        crate::logging::log_info(
            "translate_parse",
            "partial_missing",
            &format!("模型漏翻 {} 个气泡（序号: {}），未写入对应译文", missing_indices.len(), miss_str.join(",")),
        );
    }
    Ok(ParsedTranslation { translations: out, missing_indices, ..Default::default() })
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
        (Some(oi), ai) if ai.is_none_or(|a| oi < a) => {
            t.rfind('}').filter(|&e| e > oi).map_or(t, |e| &t[oi..=e])
        }
        (_, Some(ai)) => t.rfind(']').filter(|&e| e > ai).map_or(t, |e| &t[ai..=e]),
        _ => t,
    }
}
