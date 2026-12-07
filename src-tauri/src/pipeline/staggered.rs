use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use reqwest::Url;
use tauri::{AppHandle, Emitter};

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::idle_reaper::probe_loopback_unload;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::translate::{is_local_loopback_endpoint, TranslatePageContext};
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, PipelineRunSummary};
use crate::db::{repo_books, repo_glossary, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::orchestrator::{
    resolve_active_models, resolve_detector_conf_threshold, resolve_inpaint_strategy,
    resolve_mask_dilate_offset, seed_window_from_preceding, select_target_pages, BookPipelineParams,
};
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig, TranslationSource};

fn resolve_loopback_origin_for_translation(
    db: &DbManager,
    translation: TranslationSource<'_>,
) -> Option<String> {
    match translation {
        TranslationSource::Resolved(llm, _) => {
            if !is_local_loopback_endpoint(&llm.base_url) {
                return None;
            }
            Url::parse(llm.base_url.trim())
                .ok()
                .map(|u| u.origin().ascii_serialization())
        }
        TranslationSource::Stored { provider_id, .. } => {
            let settings = repo_settings::get_all_settings(db).ok()?;
            let target_id = provider_id
                .map(str::to_string)
                .or_else(|| settings.get("translation.active_provider_id").and_then(|v| v.as_str()).map(str::to_string))
                .unwrap_or_else(|| "ollama-local".to_string());
            let providers = settings.get("translation.providers").and_then(|v| v.as_array())?;
            let base_url = providers
                .iter()
                .find(|p| p.get("provider_id").and_then(|v| v.as_str()) == Some(target_id.as_str()))
                .and_then(|p| p.get("base_url").and_then(|v| v.as_str()))?;
            if !is_local_loopback_endpoint(base_url) {
                return None;
            }
            Url::parse(base_url.trim())
                .ok()
                .map(|u| u.origin().ascii_serialization())
        }
    }
}

pub(crate) async fn run_staggered_book_pages(
    app: &AppHandle,
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
) -> AppResult<PipelineRunSummary> {
    run_staggered_core(db, hub, registry, cancel_flag, params, None, |ev| {
        let _ = app.emit("pipeline:progress", ev);
    })
    .await
}

pub(crate) async fn run_staggered_core<F>(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    cancel_flag: &Arc<AtomicBool>,
    params: BookPipelineParams<'_>,
    translation_override: Option<TranslationSource<'_>>,
    mut emit: F,
) -> AppResult<PipelineRunSummary>
where
    F: FnMut(PipelineProgressEvent),
{
    let db_r = db.clone();
    let bid_r = params.book_id.to_string();
    let (book, all_pages, glossary, strategy, (act_det, act_ocr, act_inp), mask_dilate_offset, detector_conf_threshold) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let book = repo_books::get_book_summary(&db_r, &bid_r)?
                .ok_or_else(|| AppError::NotFound("书籍不存在".to_string()))?;
            let all_pages = repo_books::list_pages(&db_r, &bid_r)?;
            let raw_glossary = repo_glossary::list_glossary_terms(&db_r, Some(&bid_r))?;
            let strategy = resolve_inpaint_strategy(&db_r)?;
            let act = resolve_active_models(&db_r);
            let dil_off = resolve_mask_dilate_offset(&db_r);
            let det_conf = resolve_detector_conf_threshold(&db_r);
            Ok((book, all_pages, filter_confirmed_glossary(&raw_glossary), strategy, act, dil_off, det_conf))
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;

    let (pages, pre_skipped) = select_target_pages(
        &all_pages,
        params.only_page_id,
        params.retry_failed_only,
        params.page_indices,
        None,
    );
    let client = crate::security::endpoint::client()?;
    let translation = translation_override.unwrap_or(TranslationSource::Stored {
        provider_id: params.provider_id,
        template_id: params.template_id,
    });
    let cfg = PageRunConfig {
        book: &book,
        registry,
        hub,
        client: &client,
        translation,
        glossary: &glossary,
        strategy,
        mask_dilate_offset,
        detector_conf_threshold,
        retry_only_failed_branch: params.retry_failed_only,
        only_branch: None,
        active_detector: act_det.as_deref(),
        active_ocr: act_ocr.as_deref(),
        active_inpaint: act_inp.as_deref(),
    };

    let total_pages = pages.len();
    let (mut succeeded, mut failed, mut skipped, mut canceled) = (0usize, 0usize, pre_skipped, false);
    let incremental = params.only_page_id.is_none()
        && params.page_indices.is_none_or(|v| v.is_empty())
        && !params.retry_failed_only;
    let is_inpaint_only = |p: &PageItem| incremental && p.status == "done" && p.clean_file_missing;
    let is_translate_resume = |p: &PageItem| {
        incremental
            && !p.clean_file_missing
            && p.inpaint_status == "done"
            && p.translate_status != "done"
            && matches!(p.status.as_str(), "inpainted" | "failed")
            && !matches!(p.error_stage.as_deref(), Some("detect" | "ocr"))
    };

    // Step 0：仅当存在需要本机视觉推理的未锁页面时，最佳努力通知本地回环 LLM 卸载
    if pages.iter().any(|p| !p.page_locked && !is_translate_resume(p)) && !cancel_flag.load(Ordering::Relaxed) {
        let origin = match translation {
            TranslationSource::Resolved(_, _) => resolve_loopback_origin_for_translation(db, translation),
            TranslationSource::Stored { provider_id, template_id } => {
                let (db_o, pid_o, tid_o) = (db.clone(), provider_id.map(str::to_string), template_id.map(str::to_string));
                tokio::task::spawn_blocking(move || {
                    resolve_loopback_origin_for_translation(&db_o, TranslationSource::Stored {
                        provider_id: pid_o.as_deref(),
                        template_id: tid_o.as_deref(),
                    })
                }).await.ok().flatten()
            }
        };
        if let Some(ori) = origin {
            probe_loopback_unload(&ori).await;
        }
    }

    // Step 1：批量视觉与擦除（仅处理未锁页面；仅缺译文的断点续跑页直接进 Step 3，done && clean_file_missing 仅补擦不入翻）
    let mut translate_queue: Vec<PageItem> = Vec::new();
    let mut ran_any_visual = false;
    for (idx, page) in pages.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
        if page.page_locked {
            skipped += 1;
            continue;
        }
        if is_translate_resume(page) {
            translate_queue.push(page.clone());
            continue;
        }
        emit(PipelineProgressEvent {
            book_id: params.book_id.to_string(),
            page_id: Some(page.id.clone()),
            page_index: idx + 1,
            total_pages,
            stage: "visual".to_string(),
            message: format!("错峰 1/2 · 视觉与擦除 第 {}/{} 页（第 {} 页）", idx + 1, total_pages, page.page_index + 1),
        });
        ran_any_visual = true;
        let inpaint_only = is_inpaint_only(page);
        let branch = if inpaint_only { OnlyBranch::Inpaint } else { OnlyBranch::VisualOnly };
        let visual_cfg = PageRunConfig { only_branch: Some(branch), ..cfg };
        match run_single_page(db, page, &[], &visual_cfg).await {
            Ok(_) => {
                if inpaint_only { succeeded += 1; } else { translate_queue.push(page.clone()); }
            }
            Err(e) => {
                eprintln!("[staggered] 视觉阶段 页面 {} (第 {} 页) 失败: {e}", page.id, page.page_index + 1);
                failed += 1;
            }
        }
    }

    // Step 2：仅当本轮使用过视觉模型或槽位未空时释放显存，再进入大模型翻译
    if !canceled && cancel_flag.load(Ordering::Relaxed) {
        canceled = true;
    }
    let mut released_before_translate = false;
    if !canceled && !translate_queue.is_empty() {
        if ran_any_visual || hub.has_loaded_slots() {
            hub.release_all();
            released_before_translate = true;
            emit(PipelineProgressEvent {
                book_id: params.book_id.to_string(),
                page_id: None,
                page_index: total_pages,
                total_pages,
                stage: "visual".to_string(),
                message: "已释放本机视觉显存，切换至大模型翻译…".to_string(),
            });
        }

        // Step 3：按页顺序维护 3-5 页滑动窗口上下文并批量纯翻译
        let t_total = translate_queue.len();
        let mut window: VecDeque<TranslatePageContext> = VecDeque::with_capacity(4);
        let mut last_page_idx: Option<i64> = None;
        for (t_idx, page) in translate_queue.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                canceled = true;
                break;
            }
            emit(PipelineProgressEvent {
                book_id: params.book_id.to_string(),
                page_id: Some(page.id.clone()),
                page_index: t_idx + 1,
                total_pages: t_total,
                stage: "translate".to_string(),
                message: format!("错峰 2/2 · 大模型翻译 第 {}/{} 页（第 {} 页）", t_idx + 1, t_total, page.page_index + 1),
            });
            let is_contiguous = last_page_idx == Some(page.page_index - 1);
            if !is_contiguous || window.is_empty() {
                let (db_w, ap, pid_w) = (db.clone(), all_pages.clone(), page.id.clone());
                window = tokio::task::spawn_blocking(move || seed_window_from_preceding(&db_w, &ap, &pid_w))
                    .await
                    .map_err(|e| AppError::Channel(e.to_string()))?;
            }
            let ctx_slice: Vec<_> = window.iter().cloned().collect();
            let tr_cfg = PageRunConfig { only_branch: Some(OnlyBranch::Translate), ..cfg };
            match run_single_page(db, page, &ctx_slice, &tr_cfg).await {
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
                    eprintln!("[staggered] 翻译阶段 页面 {} (第 {} 页) 失败: {e}", page.id, page.page_index + 1);
                    failed += 1;
                }
            }
        }
    }

    if params.only_page_id.is_none() {
        hub.release_all();
    } else if !released_before_translate {
        hub.touch_activity();
    }

    emit(PipelineProgressEvent {
        book_id: params.book_id.to_string(),
        page_id: None,
        page_index: total_pages,
        total_pages,
        stage: if canceled { "canceled" } else { "finished" }.to_string(),
        message: format!("流水线完成：成功 {succeeded}，失败 {failed}，跳过 {skipped}"),
    });
    Ok(PipelineRunSummary { book_id: params.book_id.to_string(), total_pages, succeeded, failed, skipped, canceled })
}
