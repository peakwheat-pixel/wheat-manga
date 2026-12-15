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
        .and_then(|m| {
            m.get("glossary.auto_extract_on_book_run")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(true)
}

pub(crate) fn should_run_auto_glossary(db: &DbManager, book_id: &str) -> AppResult<bool> {
    if !is_auto_glossary_enabled(db) {
        return Ok(false);
    }
    let existing = repo_glossary::list_glossary_terms(db, Some(book_id))?;
    if existing.iter().any(|t| t.book_id.is_some()) {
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

fn resolve_llm_from_source(
    db: &DbManager,
    source: TranslationSource<'_>,
) -> AppResult<LlmEndpointConfig> {
    match source {
        TranslationSource::Resolved(cfg, _) => Ok(cfg.clone()),
        TranslationSource::Stored { provider_id, .. } => resolve_llm_config(db, provider_id),
    }
}

use crate::db::models_pipeline::PipelineProgressEvent;
use crate::pipeline::step_progress::{elapsed_ms_since, make_step_event};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

async fn read_terms(db: &Arc<DbManager>, book: &str) -> AppResult<Vec<GlossaryTermItem>> {
    let (db, book) = (db.clone(), book.to_owned());
    tokio::task::spawn_blocking(move || repo_glossary::list_glossary_terms(&db, Some(&book)))
        .await
        .map_err(|e| crate::error::AppError::Channel(e.to_string()))?
}

fn pending(terms: &[GlossaryTermItem]) -> bool {
    terms
        .iter()
        .any(|t| t.book_id.is_some() && crate::ai::glossary::is_unconfirmed_term(t))
}

/// 错峰模式在 OCR 后、翻译前提供限时确认。普通模式不追溯覆盖已翻译页面。
pub(crate) async fn run(
    db: &Arc<DbManager>,
    client: &Client,
    source: TranslationSource<'_>,
    book: &str,
    mode: &str,
    count: usize,
    cancel: &Arc<AtomicBool>,
    mut emit: impl FnMut(PipelineProgressEvent),
) -> Option<Vec<GlossaryTermItem>> {
    let start = Instant::now();
    let mut report = |status: &str, message: &str| {
        emit(make_step_event(
            book,
            mode,
            if mode == "staggered" { 0 } else { count },
            count,
            "glossary",
            status,
            Some(elapsed_ms_since(start)),
            None,
            message,
        ));
    };
    let task = async {
        let (db_chk, bid) = (db.clone(), book.to_owned());
        let needed = tokio::task::spawn_blocking(move || should_run_auto_glossary(&db_chk, &bid))
            .await
            .map_err(|e| crate::error::AppError::Channel(e.to_string()))??;
        if !needed {
            return Ok(None);
        }
        report("started", "正在从整卷 OCR 文字提取术语建议…");
        let cfg = resolve_llm_from_source(db, source)?;
        let mut terms = Box::pin(extract_book_glossary(db, client, &cfg, book)).await?;
        if !pending(&terms) {
            report("done", "未发现新的术语建议");
        } else if mode == "staggered" {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            report("review", "术语待确认，10 秒内确认的条目用于本轮翻译");
            while pending(&terms) && tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(250)).await;
                terms = read_terms(db, book).await?;
            }
            report("done", "本轮仅使用已确认术语，未确认的建议已保留");
        } else {
            report("pending", "翻译已完成，新增术语请确认后重译");
        }
        Ok::<_, crate::error::AppError>(Some(filter_confirmed_glossary(&terms)))
    };
    let aborted = async {
        while !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let result = tokio::select! {
        _ = aborted => return None,
        r = Box::pin(task) => r,
    };
    result.unwrap_or_else(|e| {
        crate::logging::log_error(
            "glossary",
            "auto_extract",
            &e.to_string(),
            serde_json::json!({"book_id":book}),
        );
        report("failed", &format!("术语提取失败，翻译继续。{e}"));
        None
    })
}
