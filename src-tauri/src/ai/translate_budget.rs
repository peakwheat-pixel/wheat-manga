use super::translate::{is_local_loopback_endpoint, LlmEndpointConfig, ParsedTranslation, TranslateBubbleInput, TranslationRequest};
use crate::error::{AppError, AppResult};
use serde_json::{json, Value};
use std::collections::HashMap;

const MAX_SPLIT_DEPTH: u8 = 4;
const ANTI_REPEAT_HINT: &str = "\n注意：译文请简洁自然，严禁重复输出无意义的字符、语气词或标点循环。";

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RoundOptions {
    pub anti_repeat: bool,
    pub expand_max_tokens: bool,
    pub bypass_schema: bool,
}

/// 仅在关闭思考模式时按批次规模计算安全 max_tokens，防止退化循环耗尽整段上下文；
/// 思考模型（disable_thinking=false）不加紧限制，避免误截断推理链。
pub(crate) fn estimate_max_tokens(
    cfg: &LlmEndpointConfig,
    targets: &[TranslateBubbleInput],
    draft: Option<&HashMap<String, String>>,
    expand: bool,
) -> Option<u64> {
    if !cfg.disable_thinking {
        return None;
    }
    let base_chars: usize = targets
        .iter()
        .map(|b| {
            let src = b.source_text.chars().count();
            let dr = draft.and_then(|d| d.get(&b.id)).map(|s| s.chars().count()).unwrap_or(0);
            src.max(dr)
        })
        .sum();
    let raw = (base_chars as u64)
        .saturating_mul(3)
        .saturating_add((targets.len() as u64).saturating_mul(32))
        .saturating_add(256);
    let cap = if expand {
        raw.saturating_mul(3).saturating_div(2).clamp(1536, 4096)
    } else {
        raw.clamp(1024, 4096)
    };
    Some(cap)
}

pub(super) fn apply_round_options(
    body: &mut Value,
    cfg: &LlmEndpointConfig,
    targets: &[TranslateBubbleInput],
    draft: Option<&HashMap<String, String>>,
    opts: RoundOptions,
) {
    if let Some(cap) = estimate_max_tokens(cfg, targets, draft, opts.expand_max_tokens) {
        body["max_tokens"] = json!(cap);
    }
    if opts.anti_repeat {
        body["temperature"] = json!(0.55);
        body["frequency_penalty"] = json!(0.35);
        body["presence_penalty"] = json!(0.2);
        if is_local_loopback_endpoint(&cfg.base_url) {
            body["repetition_penalty"] = json!(1.12);
        }
        if let Some(sys) = body["messages"][0]["content"].as_str() {
            if !sys.contains("严禁重复输出无意义的字符") {
                body["messages"][0]["content"] = json!(format!("{sys}{ANTI_REPEAT_HINT}"));
            }
        }
    }
}

/// 极保守复读机退化检测：避免模型在 max_tokens 内吐出几百字重复字符后恰好闭合 JSON 被误判为成功。
/// 仅拦截明显异常（单字符连重复 >= 24 次，或超长且超原文 12 倍并含短语连重复 >= 8 次），对正常拟声词零误杀。
pub(crate) fn has_degenerate_repetition(source: &str, translated: &str) -> bool {
    let chars: Vec<char> = translated.chars().collect();
    if chars.len() < 24 {
        return false;
    }
    let mut run = 1usize;
    for w in chars.windows(2) {
        if w[0] == w[1] {
            run += 1;
            if run >= 24 {
                return true;
            }
        } else {
            run = 1;
        }
    }
    let src_len = source.chars().count().max(1);
    if chars.len() < 120 || chars.len() <= src_len.saturating_mul(12) {
        return false;
    }
    for pat_len in 2..=16 {
        let need = pat_len * 8;
        if chars.len() < need {
            break;
        }
        let mut i = 0;
        while i + need <= chars.len() {
            let pat = &chars[i..i + pat_len];
            let mut reps = 1usize;
            let mut pos = i + pat_len;
            while pos + pat_len <= chars.len() && &chars[pos..pos + pat_len] == pat {
                reps += 1;
                if reps >= 8 {
                    return true;
                }
                pos += pat_len;
            }
            i += if reps > 1 { pat_len * reps } else { 1 };
        }
    }
    false
}

struct SubTask<'a> {
    rows: &'a [TranslateBubbleInput],
    depth: u8,
    tier: u8,
    use_history: bool,
}

impl TranslationRequest<'_> {
    /// 上下文超限或输出截断/退化时的自愈调度：
    /// 1) LocalInput / ContextLimit：去历史上下文 → 二分拆批；
    /// 2) OutputTruncated（含复读退化）：Tier 1 破环重试 → Tier 2 去历史破环 → Tier 3 二分拆批 → Tier 4 最小批去 schema 兜底。
    /// 所有子请求保留原编号与必需预览图，且每次迭代均检查取消并限制最大尝试数。
    pub async fn round(&self, draft: Option<&HashMap<String, String>>) -> AppResult<ParsedTranslation> {
        let mut parts = vec![SubTask {
            rows: self.bubbles,
            depth: 0,
            tier: 0,
            use_history: !self.context_window.is_empty(),
        }];
        let mut out = ParsedTranslation::default();
        let max_attempts = (self.bubbles.len().min(16) * 3).max(8);
        let mut attempts = 0usize;

        while let Some(task) = parts.pop() {
            if let Some(err) = crate::pipeline::cancel_scope::check_canceled() {
                return Err(err);
            }
            if let Some(d) = draft {
                if !task.rows.iter().any(|b| d.contains_key(&b.id)) {
                    continue;
                }
            }
            if attempts >= max_attempts {
                if out.translations.is_empty() {
                    return Err(AppError::OutputTruncated);
                }
                self.record_partial_failure(&mut out, draft, &AppError::OutputTruncated);
                break;
            }
            attempts += 1;
            let part = Self {
                bubbles: task.rows,
                context_window: if task.use_history { self.context_window } else { &[] },
                ..*self
            };
            let opts = match task.tier {
                0 => RoundOptions::default(),
                1 => RoundOptions { anti_repeat: true, expand_max_tokens: true, bypass_schema: false },
                _ => RoundOptions { anti_repeat: true, expand_max_tokens: true, bypass_schema: true },
            };
            match Box::pin(part.send_round_with_options(draft, opts)).await {
                Err(AppError::LocalInput(_)) if task.use_history => {
                    crate::logging::log_info("translate", "local_input_retry", "本机拒绝输入，去掉历史上下文后重试一次");
                    parts.push(SubTask { use_history: false, ..task });
                }
                Err(AppError::ContextLimit) if task.use_history => {
                    parts.push(SubTask { use_history: false, ..task });
                }
                Err(AppError::ContextLimit) if task.rows.len() > 1 && task.depth < MAX_SPLIT_DEPTH => {
                    let (a, b) = task.rows.split_at(task.rows.len() / 2);
                    parts.push(SubTask { rows: b, depth: task.depth + 1, ..task });
                    parts.push(SubTask { rows: a, depth: task.depth + 1, ..task });
                }
                Err(AppError::OutputTruncated) => {
                    if task.tier == 0 {
                        crate::logging::log_info("translate", "trunc_retry", &format!("输出截断或退化（{} 个气泡），启用防重复破环重试", task.rows.len()));
                        parts.push(SubTask { tier: 1, ..task });
                    } else if task.use_history {
                        crate::logging::log_info("translate", "trunc_drop_ctx", &format!("破环重试仍截断（{} 个气泡），去掉历史上下文后重试", task.rows.len()));
                        parts.push(SubTask { use_history: false, ..task });
                    } else if task.rows.len() > 1 && task.depth < MAX_SPLIT_DEPTH {
                        crate::logging::log_info("translate", "trunc_split", &format!("输出仍截断（{} 个气泡），二分拆批恢复", task.rows.len()));
                        let (a, b) = task.rows.split_at(task.rows.len() / 2);
                        parts.push(SubTask { rows: b, depth: task.depth + 1, tier: 1, use_history: false });
                        parts.push(SubTask { rows: a, depth: task.depth + 1, tier: 1, use_history: false });
                    } else if task.tier < 2 && super::translate_structured::use_schema(self.cfg) {
                        crate::logging::log_info("translate", "trunc_bypass_schema", "最小批仍被结构化约束截断，改用兼容自由 JSON 兜底一次");
                        parts.push(SubTask { tier: 2, use_history: false, ..task });
                    } else if out.translations.is_empty() {
                        return Err(AppError::OutputTruncated);
                    } else {
                        self.record_partial_failure(&mut out, draft, &AppError::OutputTruncated);
                        break;
                    }
                }
                Err(error) if out.translations.is_empty() => return Err(error),
                Err(error) => {
                    self.record_partial_failure(&mut out, draft, &error);
                    break;
                }
                Ok(parsed) => {
                    out.translations.extend(parsed.translations);
                    out.missing_indices.extend(parsed.missing_indices);
                }
            }
        }
        Ok(out)
    }

    fn record_partial_failure(
        &self,
        out: &mut ParsedTranslation,
        draft: Option<&HashMap<String, String>>,
        error: &AppError,
    ) {
        crate::logging::log_info("translate", "partial_batch", "子批未完成，保留已成功编号");
        if draft.is_some() && out.review_error.is_none() {
            out.review_error = Some(error.to_string());
        }
        for b in self.bubbles {
            if !out.translations.contains_key(&b.id) && !out.missing_indices.contains(&b.index) {
                out.missing_indices.push(b.index);
            }
        }
    }
}
