use reqwest::Client;
use serde::Deserialize;

use crate::ai::translate::{post_chat_completion, strip_json_fence, strip_think_blocks, LlmEndpointConfig};
use crate::db::models_pipeline::{GlossaryTermItem, SaveGlossaryInput};
use crate::db::{repo_books, repo_glossary, repo_regions, DbManager};
use crate::error::AppResult;

#[derive(Deserialize)]
struct ExtractedTerm {
    source_term: String,
    target_term: String,
    #[serde(default)]
    is_do_not_translate: bool,
    #[serde(default)]
    note: Option<String>,
}

/// 整卷 OCR 文本汇总并调用外部 LLM 提取高频人名/专有名词建议，落入书籍术语表供 10 秒快速确认
pub async fn extract_book_glossary(
    db: &DbManager,
    client: &Client,
    cfg: &LlmEndpointConfig,
    book_id: &str,
) -> AppResult<Vec<GlossaryTermItem>> {
    let pages = repo_books::list_pages(db, book_id)?;
    let mut lines = Vec::new();
    for p in &pages {
        for r in repo_regions::list_page_regions(db, &p.id)? {
            let txt = r.source_text.trim();
            if !txt.is_empty() {
                lines.push(txt.to_string());
            }
        }
    }
    if lines.is_empty() {
        return repo_glossary::list_glossary_terms(db, Some(book_id));
    }

    let sample = lines.into_iter().take(240).collect::<Vec<_>>().join("\n");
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
                "content": sample
            }
        ]
    });

    let raw = post_chat_completion(client, cfg, &body).await?;
    let no_think = strip_think_blocks(&raw);
    let cleaned = strip_json_fence(&no_think);
    let parsed: Vec<ExtractedTerm> = serde_json::from_str(cleaned).unwrap_or_default();

    let existing = repo_glossary::list_glossary_terms(db, Some(book_id))?;
    for item in parsed {
        let src = item.source_term.trim();
        if src.is_empty() || existing.iter().any(|e| e.source_term == src) {
            continue;
        }
        let _ = repo_glossary::upsert_glossary_term(
            db,
            SaveGlossaryInput {
                id: None,
                book_id: Some(book_id.to_string()),
                source_term: src.to_string(),
                target_term: item.target_term,
                is_do_not_translate: item.is_do_not_translate,
                note: item.note,
            },
        );
    }

    repo_glossary::list_glossary_terms(db, Some(book_id))
}
