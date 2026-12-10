use std::sync::Arc;

use reqwest::Client;

use crate::ai::glossary::{extract_book_glossary, filter_confirmed_glossary};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models_pipeline::GlossaryTermItem;
use crate::db::{repo_books, repo_glossary, repo_regions, repo_settings, DbManager};
use crate::error::AppResult;
use crate::pipeline::page_runner::TranslationSource;
use crate::pipeline::region_ops::resolve_llm_config;

const MIN_OCR_LINES_FOR_AUTO_GLOSSARY: usize = 6;

pub(crate) fn is_auto_glossary_enabled(db: &DbManager) -> bool {
    repo_settings::get_all_settings(db)
        .ok()
        .and_then(|m| m.get("glossary.auto_extract_on_book_run").and_then(|v| v.as_bool()))
        .unwrap_or(true)
}

pub(crate) fn should_run_auto_glossary(db: &DbManager, book_id: &str) -> AppResult<bool> {
    if !is_auto_glossary_enabled(db) {
        return Ok(false);
    }
    let existing = repo_glossary::list_glossary_terms(db, Some(book_id))?;
    if !existing.is_empty() {
        return Ok(false);
    }
    let pages = repo_books::list_pages(db, book_id)?;
    let mut non_empty_lines = 0usize;
    for p in pages {
        for r in repo_regions::list_page_regions(db, &p.id)? {
            if !r.source_text.trim().is_empty() {
                non_empty_lines += 1;
                if non_empty_lines >= MIN_OCR_LINES_FOR_AUTO_GLOSSARY {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn resolve_llm_from_source(db: &DbManager, source: TranslationSource<'_>) -> AppResult<LlmEndpointConfig> {
    match source {
        TranslationSource::Resolved(cfg, _) => Ok(cfg.clone()),
        TranslationSource::Stored { provider_id, .. } => resolve_llm_config(db, provider_id),
    }
}

/// 整卷翻译/错峰一键翻时，若本卷术语表为空且已识别足够对白，则自动调用大模型提取待确认术语表。
/// 提取失败仅记入错误日志，绝不阻断翻译主流程。
pub(crate) async fn maybe_auto_extract_book_glossary<F: FnOnce()>(
    db: &Arc<DbManager>,
    client: &Client,
    source: TranslationSource<'_>,
    book_id: &str,
    on_start: F,
) -> Option<Vec<GlossaryTermItem>> {
    let db_chk = db.clone();
    let bid_chk = book_id.to_string();
    let needed = tokio::task::spawn_blocking(move || should_run_auto_glossary(&db_chk, &bid_chk))
        .await
        .ok()
        .and_then(|r| r.ok())
        .unwrap_or(false);
    if !needed {
        return None;
    }
    on_start();

    let db_cfg = db.clone();
    let llm_res = match source {
        TranslationSource::Resolved(cfg, _) => Ok(cfg.clone()),
        TranslationSource::Stored { provider_id, .. } => {
            let pid = provider_id.map(str::to_string);
            tokio::task::spawn_blocking(move || resolve_llm_from_source(&db_cfg, TranslationSource::Stored { provider_id: pid.as_deref(), template_id: None }))
                .await
                .map_err(|e| crate::error::AppError::Channel(e.to_string()))
                .and_then(|r| r)
        }
    };
    let llm = match llm_res {
        Ok(cfg) => cfg,
        Err(e) => {
            crate::logging::log_error("glossary", "auto_extract_cfg", &e.to_string(), serde_json::json!({ "book_id": book_id }));
            return None;
        }
    };

    match extract_book_glossary(db, client, &llm, book_id).await {
        Ok(items) => Some(filter_confirmed_glossary(&items)),
        Err(e) => {
            crate::logging::log_error("glossary", "auto_extract", &e.to_string(), serde_json::json!({ "book_id": book_id }));
            None
        }
    }
}
