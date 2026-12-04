use reqwest::Client;
use serde::Deserialize;

use crate::ai::translate::{
    post_chat_completion, strip_json_fence, strip_think_blocks, LlmEndpointConfig,
};
use crate::db::models_pipeline::{GlossaryTermItem, SaveGlossaryInput};
use crate::db::{repo_books, repo_glossary, repo_regions, DbManager};
use crate::error::{AppError, AppResult};

#[derive(Deserialize)]
struct ExtractedTerm {
    source_term: String,
    target_term: String,
    #[serde(default)]
    is_do_not_translate: bool,
    #[serde(default)]
    note: Option<String>,
}

/// 判断术语是否处于自动提取待确认状态（note 为 auto 或 auto: ...）
pub fn is_unconfirmed_term(term: &GlossaryTermItem) -> bool {
    term.note
        .as_deref()
        .map(str::trim)
        .is_some_and(|n| n == "auto" || n.starts_with("auto:"))
}

/// 仅过滤出人工确认/手工添加的术语，防止自动提取未确认误译进入翻译硬约束
pub fn filter_confirmed_glossary(items: &[GlossaryTermItem]) -> Vec<GlossaryTermItem> {
    items
        .iter()
        .filter(|t| !is_unconfirmed_term(t))
        .cloned()
        .collect()
}

/// 从整卷多页均匀采样最多 max_lines 行 OCR 对白，避免长卷只采到前几页
pub(crate) fn sample_lines_evenly(page_lines: &[Vec<String>], max_lines: usize) -> Vec<String> {
    let flat: Vec<String> = page_lines.iter().flat_map(|v| v.iter().cloned()).collect();
    if flat.len() <= max_lines {
        return flat;
    }
    let mut out = Vec::with_capacity(max_lines);
    let step = flat.len() as f64 / max_lines.max(1) as f64;
    for i in 0..max_lines {
        let idx = ((i as f64 * step).floor() as usize).min(flat.len() - 1);
        out.push(flat[idx].clone());
    }
    out
}

/// 整卷 OCR 文本均匀采样汇总并调用外部 LLM 提取专有名词建议，标为 auto 待确认入库
pub async fn extract_book_glossary(
    db: &DbManager,
    client: &Client,
    cfg: &LlmEndpointConfig,
    book_id: &str,
) -> AppResult<Vec<GlossaryTermItem>> {
    let pages = repo_books::list_pages(db, book_id)?;
    let mut page_lines = Vec::with_capacity(pages.len());
    for p in &pages {
        let mut lines = Vec::new();
        for r in repo_regions::list_page_regions(db, &p.id)? {
            let txt = r.source_text.trim();
            if !txt.is_empty() {
                lines.push(txt.to_string());
            }
        }
        if !lines.is_empty() {
            page_lines.push(lines);
        }
    }
    let sampled = sample_lines_evenly(&page_lines, 240);
    if sampled.is_empty() {
        return repo_glossary::list_glossary_terms(db, Some(book_id));
    }

    let body = serde_json::json!({
        "model": cfg.model,
        "temperature": 0.2,
        "messages": [
            {
                "role": "system",
                "content": "从漫画对白中提取反复出现的人名、地名、招式与专有名词，返回 JSON 数组：[{\"source_term\":\"...\",\"target_term\":\"...\",\"is_do_not_translate\":false,\"note\":\"...\"}]，不要输出 Markdown 或多余解释。"
            },
            {
                "role": "user",
                "content": sampled.join("\n")
            }
        ]
    });

    let raw = post_chat_completion(client, cfg, &body).await?;
    let no_think = strip_think_blocks(&raw);
    let cleaned = strip_json_fence(&no_think);
    let parsed: Vec<ExtractedTerm> = serde_json::from_str(cleaned).map_err(|e| {
        let preview: String = cleaned.chars().take(160).collect();
        AppError::Validation(format!("解析术语 JSON 失败: {e}; 原文: {preview}"))
    })?;

    let existing = repo_glossary::list_glossary_terms(db, Some(book_id))?;
    for item in parsed {
        let src = item.source_term.trim();
        if src.is_empty() || existing.iter().any(|e| e.source_term == src) {
            continue;
        }
        let tagged_note = match item.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(n) => format!("auto: {n}"),
            None => "auto".to_string(),
        };
        let _ = repo_glossary::upsert_glossary_term(
            db,
            SaveGlossaryInput {
                id: None,
                book_id: Some(book_id.to_string()),
                source_term: src.to_string(),
                target_term: item.target_term,
                is_do_not_translate: item.is_do_not_translate,
                note: Some(tagged_note),
            },
        );
    }

    repo_glossary::list_glossary_terms(db, Some(book_id))
}
