use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use reqwest::Client;
use tauri::{AppHandle, Emitter};

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::translate::TranslatePageContext;
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, PipelineRunSummary};
use crate::db::repo_regions::list_page_regions;
use crate::db::{repo_books, repo_glossary, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig};
pub use crate::pipeline::region_ops::{
    re_inpaint_single_region, resolve_active_models, resolve_inpaint_strategy, resolve_llm_config,
    resolve_template, retranslate_single_region,
};

pub struct BookPipelineParams<'a> {
    pub book_id: &'a str,
    pub only_page_id: Option<&'a str>,
    pub retry_failed_only: bool,
    pub only_branch: Option<OnlyBranch>,
    pub template_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
}

/// 筛选需要进入流水线的页面（纯函数便于单测覆盖：增量跳过 done、失败重跑涵盖中途中断页）
pub(crate) fn select_target_pages(
    all_pages: &[PageItem],
    only_page_id: Option<&str>,
    retry_failed_only: bool,
) -> (Vec<PageItem>, usize) {
    if let Some(pid) = only_page_id {
        let matched = all_pages.iter().filter(|p| p.id == pid).cloned().collect();
        return (matched, 0);
    }
    if retry_failed_only {
        let targets = all_pages
            .iter()
            .filter(|p| {
                p.status == "failed"
                    || p.translate_status == "failed"
                    || p.inpaint_status == "failed"
                    || p.error_message.as_deref().is_some_and(|m| m.contains("漏翻"))
                    || (!matches!(p.status.as_str(), "pending" | "done")
                        && (p.translate_status == "pending" || p.inpaint_status == "pending"))
            })
            .cloned()
            .collect();
        return (targets, 0);
    }
    // 整卷批翻默认走增量语义：跳过已完成且底图未缺失的页，防止覆盖人工结果与重复算力浪费
    let mut targets = Vec::new();
    let mut pre_skipped = 0usize;
    for p in all_pages {
        if p.status == "done" && !p.clean_file_missing {
            pre_skipped += 1;
        } else {
            targets.push(p.clone());
        }
    }
    (targets, pre_skipped)
}

fn seed_window_from_preceding(
    db: &DbManager,
    all_pages: &[PageItem],
    cur_page_id: &str,
) -> VecDeque<TranslatePageContext> {
    let mut win = VecDeque::with_capacity(4);
    let Some(pos) = all_pages.iter().position(|p| p.id == cur_page_id) else {
        return win;
    };
    for prev in all_pages[pos.saturating_sub(3)..pos].iter() {
        if let Ok(regs) = list_page_regions(db, &prev.id) {
            let lines: Vec<String> = regs.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect();
            if !lines.is_empty() {
                win.push_back(TranslatePageContext {
                    page_label: format!("第 {} 页", prev.page_index + 1),
                    lines,
                });
            }
        }
    }
    win
}

pub async fn run_book_pages(
    app: &AppHandle,
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
) -> AppResult<PipelineRunSummary> {
    let db_r = db.clone();
    let bid_r = params.book_id.to_string();
    let tid_r = params.template_id.map(str::to_string);
    let pid_r = params.provider_id.map(str::to_string);
    let (book, all_pages, llm_cfg, template, glossary, strategy, (act_det, act_ocr, act_inp)) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let book = repo_books::get_book_summary(&db_r, &bid_r)?
                .ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))?;
            let all_pages = repo_books::list_pages(&db_r, &bid_r)?;
            let llm_cfg = resolve_llm_config(&db_r, pid_r.as_deref())?;
            let template = resolve_template(&db_r, tid_r.as_deref())?;
            let raw_glossary = repo_glossary::list_glossary_terms(&db_r, Some(&bid_r))?;
            let strategy = resolve_inpaint_strategy(&db_r)?;
            let act = resolve_active_models(&db_r);
            Ok((book, all_pages, llm_cfg, template, filter_confirmed_glossary(&raw_glossary), strategy, act))
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    let (pages, pre_skipped) = select_target_pages(&all_pages, params.only_page_id, params.retry_failed_only);
    let client = Client::new();

    let cfg = PageRunConfig {
        book: &book,
        registry,
        hub,
        client: &client,
        llm_cfg: &llm_cfg,
        template: &template,
        glossary: &glossary,
        strategy,
        retry_only_failed_branch: params.retry_failed_only,
        only_branch: params.only_branch,
        active_detector: act_det.as_deref(),
        active_ocr: act_ocr.as_deref(),
        active_inpaint: act_inp.as_deref(),
    };

    let total_pages = pages.len();
    let (mut succeeded, mut failed, mut skipped, mut canceled) = (0usize, 0usize, pre_skipped, false);
    let mut window: VecDeque<TranslatePageContext> = VecDeque::with_capacity(4);
    let mut last_page_idx: Option<i64> = None;

    for (idx, page) in pages.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        let _ = app.emit("pipeline:progress", PipelineProgressEvent {
            book_id: params.book_id.to_string(),
            page_id: Some(page.id.clone()),
            page_index: idx + 1,
            total_pages,
            stage: "running".to_string(),
            message: format!("正在处理第 {} 页 ({}/{})", page.page_index + 1, idx + 1, total_pages),
        });
        if page.page_locked {
            skipped += 1;
            continue;
        }
        let is_contiguous = last_page_idx == Some(page.page_index - 1);
        if (params.retry_failed_only || params.only_page_id.is_some()) && (window.is_empty() || !is_contiguous) {
            let db_w = db.clone();
            let ap = all_pages.clone();
            let pid_w = page.id.clone();
            window = tokio::task::spawn_blocking(move || seed_window_from_preceding(&db_w, &ap, &pid_w))
                .await
                .map_err(|e| AppError::Channel(e.to_string()))?;
        }
        // 整卷增量批翻遇到「已完成但底图缓存缺失」的页时仅补跑擦除分支，绝不覆盖译文
        let page_branch = if params.only_page_id.is_none()
            && !params.retry_failed_only
            && page.status == "done"
            && page.clean_file_missing
        {
            Some(OnlyBranch::Inpaint)
        } else {
            cfg.only_branch
        };
        let page_cfg = PageRunConfig { only_branch: page_branch, ..cfg };
        let ctx_slice: Vec<_> = window.iter().cloned().collect();
        match run_single_page(db, page, &ctx_slice, &page_cfg).await {
            Ok(lines) => {
                succeeded += 1;
                last_page_idx = Some(page.page_index);
                if !lines.is_empty() {
                    if window.len() >= 4 { window.pop_front(); }
                    window.push_back(TranslatePageContext {
                        page_label: format!("第 {} 页", page.page_index + 1),
                        lines,
                    });
                }
            }
            Err(e) => {
                eprintln!("[pipeline] 页面 {} (第 {} 页) 处理失败: {e}", page.id, page.page_index + 1);
                failed += 1;
            }
        }
    }

    if params.only_page_id.is_none() {
        hub.release_vram();
    } else {
        hub.touch_activity();
    }

    let _ = app.emit("pipeline:progress", PipelineProgressEvent {
        book_id: params.book_id.to_string(),
        page_id: None,
        page_index: total_pages,
        total_pages,
        stage: if canceled { "canceled" } else { "finished" }.to_string(),
        message: format!("流水线完成：成功 {succeeded}，失败 {failed}，跳过 {skipped}"),
    });

    Ok(PipelineRunSummary { book_id: params.book_id.to_string(), total_pages, succeeded, failed, skipped, canceled })
}
