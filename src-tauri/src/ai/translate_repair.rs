use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::ai::translate::TranslateBubbleInput;

/// 去除 JSON 字符串外部、右大/中括号前的尾随逗号（避免破坏字符串值内部的逗号）
pub(crate) fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut escape = false;
    while i < bytes.len() {
        let ch = input[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        if in_str {
            out.push(ch);
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += ch_len;
            continue;
        }
        if ch == '"' {
            in_str = true;
            out.push(ch);
            i += ch_len;
            continue;
        }
        if ch == ',' {
            let rest = input[i + ch_len..].trim_start();
            if rest.starts_with('}') || rest.starts_with(']') {
                i += ch_len;
                continue;
            }
        }
        out.push(ch);
        i += ch_len;
    }
    out
}

/// 扫描文本中全部平衡的 `{ ... }` 块（字符串内部括号忽略）
pub(crate) fn extract_balanced_objects(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_str = false;
    let mut escape = false;
    for (idx, ch) in text.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    start = Some(idx);
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    if let Some(s) = start.take() {
                        out.push(&text[s..=idx]);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn decode_loose_json_string(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len() + 8);
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\\' => match chars.peek().copied() {
                Some('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => {
                    escaped.push('\\');
                    escaped.push(chars.next().unwrap());
                }
                Some('u') => {
                    let look: String = chars.clone().skip(1).take(4).collect();
                    if look.len() == 4 && look.chars().all(|c| c.is_ascii_hexdigit()) {
                        escaped.push('\\');
                        escaped.push(chars.next().unwrap());
                    } else {
                        escaped.push_str("\\\\");
                    }
                }
                _ => escaped.push_str("\\\\"),
            },
            other => escaped.push(other),
        }
    }
    serde_json::from_str::<String>(&format!("\"{escaped}\"")).unwrap_or_else(|_| raw.to_string())
}

struct KvAnchor {
    sep_pos: usize,
    key_idx: usize,
    val_start: usize,
}

fn parse_anchor_at(inner: &str, start_after_sep: usize, sep_pos: usize, valid: &HashSet<usize>) -> Option<KvAnchor> {
    let bytes = inner.as_bytes();
    let mut p = start_after_sep;
    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if bytes.get(p).copied() != Some(b'"') {
        return None;
    }
    p += 1;
    let key_start = p;
    while p < bytes.len() && bytes[p].is_ascii_digit() {
        p += 1;
    }
    if p == key_start || bytes.get(p).copied() != Some(b'"') {
        return None;
    }
    let key_idx = inner[key_start..p].parse::<usize>().ok()?;
    if !valid.contains(&key_idx) {
        return None;
    }
    p += 1;
    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if bytes.get(p).copied() != Some(b':') {
        return None;
    }
    p += 1;
    while p < bytes.len() && bytes[p].is_ascii_whitespace() {
        p += 1;
    }
    if bytes.get(p).copied() != Some(b'"') {
        return None;
    }
    Some(KvAnchor { sep_pos, key_idx, val_start: p + 1 })
}

/// 宽松恢复「字符串值内部含未转义英文双引号」的伪 JSON 对象（如 `"0": ""死人之王"..."`）
pub(crate) fn try_parse_loose_kv_object(
    text: &str,
    bubbles: &[TranslateBubbleInput],
) -> Option<HashMap<String, Value>> {
    if bubbles.is_empty() {
        return None;
    }
    let open = text.find('{')?;
    let close = text.rfind('}')?;
    if close <= open + 1 {
        return None;
    }
    let inner = &text[open + 1..close];
    let valid: HashSet<usize> = bubbles.iter().map(|b| b.index).collect();
    let mut seen = HashSet::new();
    let mut anchors = Vec::new();

    if let Some(first) = parse_anchor_at(inner, 0, 0, &valid) {
        seen.insert(first.key_idx);
        anchors.push(first);
    }
    for (idx, b) in inner.bytes().enumerate() {
        if b != b',' {
            continue;
        }
        // 仅当逗号左侧（跳过空白）是上一个字符串值的闭引号，且右侧紧跟 "数字": " 时才认定为键边界
        if !inner[..idx].trim_end().ends_with('"') {
            continue;
        }
        if let Some(next) = parse_anchor_at(inner, idx + 1, idx, &valid) {
            if seen.insert(next.key_idx) {
                anchors.push(next);
            }
        }
    }
    if anchors.is_empty() {
        return None;
    }

    let mut out = HashMap::with_capacity(anchors.len());
    for i in 0..anchors.len() {
        let seg_end = if i + 1 < anchors.len() { anchors[i + 1].sep_pos } else { inner.len() };
        if seg_end < anchors[i].val_start {
            return None;
        }
        let mut raw_seg = inner[anchors[i].val_start..seg_end].trim_end();
        if i + 1 == anchors.len() {
            raw_seg = raw_seg.trim_end_matches(',').trim_end();
        }
        let val_inner = raw_seg.strip_suffix('"')?;
        out.insert(anchors[i].key_idx.to_string(), Value::String(decode_loose_json_string(val_inner)));
    }
    (!out.is_empty()).then_some(out)
}
