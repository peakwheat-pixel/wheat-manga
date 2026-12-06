use std::sync::Arc;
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

/// 整卷 OCR 文本均匀采样汇总并调用外部 LLM 提取专有名词建议，库操作全部移入阻塞池防占用异步线程
pub async fn extract_book_glossary(
    db: &Arc<DbManager>,
    client: &Client,
    cfg: &LlmEndpointConfig,
    book_id: &str,
) -> AppResult<Vec<GlossaryTermItem>> {
    let db_r = db.clone();
    let bid_r = book_id.to_string();
    let page_lines = tokio::task::spawn_blocking(move || -> AppResult<Vec<Vec<String>>> {
        let pages = repo_books::list_pages(&db_r, &bid_r)?;
        let mut pl = Vec::with_capacity(pages.len());
        for p in &pages {
            let mut lines = Vec::new();
            for r in repo_regions::list_page_regions(&db_r, &p.id)? {
                let txt = r.source_text.trim();
                if !txt.is_empty() {
                    lines.push(txt.to_string());
                }
            }
            if !lines.is_empty() {
                pl.push(lines);
            }
        }
        Ok(pl)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;
    let sampled = sample_lines_evenly(&page_lines, 240);
    if sampled.is_empty() {
        let db_q = db.clone();
        let bid_q = book_id.to_string();
        return tokio::task::spawn_blocking(move || repo_glossary::list_glossary_terms(&db_q, Some(&bid_q)))
            .await
            .map_err(|e| AppError::Channel(e.to_string()))?;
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
    let parsed: Vec<ExtractedTerm> = serde_json::from_str(cleaned)
        .map_err(|_| AppError::Validation("解析术语提取结果 JSON 格式失败（响应非合法术语数组）".to_string()))?;

    let db_w = db.clone();
    let bid_w = book_id.to_string();
    tokio::task::spawn_blocking(move || -> AppResult<Vec<GlossaryTermItem>> {
        let existing = repo_glossary::list_glossary_terms(&db_w, Some(&bid_w))?;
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
                &db_w,
                SaveGlossaryInput {
                    id: None,
                    book_id: Some(bid_w.clone()),
                    source_term: src.to_string(),
                    target_term: item.target_term,
                    is_do_not_translate: item.is_do_not_translate,
                    note: Some(tagged_note),
                },
            );
        }
        repo_glossary::list_glossary_terms(&db_w, Some(&bid_w))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use crate::ai::translate::{is_local_loopback_endpoint, strip_json_fence};

    #[test]
    fn loopback_detection_and_json_fence_extraction() {
        assert!(is_local_loopback_endpoint("http://127.0.0.1:11434/v1"));
        assert!(is_local_loopback_endpoint("http://localhost:8080/v1"));
        assert!(is_local_loopback_endpoint("http://[::1]:11434/v1"));
        assert!(!is_local_loopback_endpoint("https://api.openai.com/v1"));

        let wrapped = "好的，这是翻译结果：\n```json\n{\"0\": \"你好\"}\n```\n请查收";
        let extracted = strip_json_fence(wrapped);
        let parsed: serde_json::Value = serde_json::from_str(extracted).unwrap();
        assert_eq!(parsed["0"], "你好");

        let bare = "输出如下 {\"0\": \"测试\"} 完毕";
        let parsed2: serde_json::Value = serde_json::from_str(strip_json_fence(bare)).unwrap();
        assert_eq!(parsed2["0"], "测试");

        assert!(serde_json::from_str::<serde_json::Value>(strip_json_fence("完全没有合法内容")).is_err());
    }
}
