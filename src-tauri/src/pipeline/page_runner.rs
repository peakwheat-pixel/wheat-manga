use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use reqwest::Client;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::InpaintStrategy;
use crate::ai::translate::{LlmEndpointConfig, TranslateBubbleInput, TranslatePageContext};
use crate::db::models::{BookSummary, PageItem, PromptTemplateItem};
use crate::db::models_pipeline::{GlossaryTermItem, RegionItem};
use crate::db::repo_regions::{
    commit_page_translation, mark_page_failed, update_page_inpaint_result,
    update_page_translate_result, BranchState,
};
use crate::db::{repo_regions, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::cancel_scope;
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint_filtered, PageInpaintJob};
use crate::pipeline::page_stages::{run_detect_and_ocr, run_detect_only, run_ocr_stage};
pub use crate::pipeline::page_stages::OnlyBranch;
use crate::pipeline::page_translate::request_page_translation;
use super::page_state_writes::{log_write_failure, report_write_outcome};
use super::retry;
use super::step_progress::{elapsed_ms_since, report_step};

#[derive(Clone, Copy)]
pub enum TranslationSource<'a> {
    Stored { provider_id: Option<&'a str>, template_id: Option<&'a str> },
    Resolved(&'a LlmEndpointConfig, &'a PromptTemplateItem),
}

#[derive(Clone, Copy)]
pub struct PageRunConfig<'a> {
    pub book: &'a BookSummary,
    pub registry: &'a [ModelPluginInfo],
    pub hub: &'a Arc<EngineHub>,
    pub client: &'a Client,
    pub translation: TranslationSource<'a>,
    pub glossary: &'a [GlossaryTermItem],
    pub strategy: InpaintStrategy,
    pub mask_dilate_offset: i32,
    pub detector_conf_threshold: Option<f32>,
    pub retry_only_failed_branch: bool,
    pub only_branch: Option<OnlyBranch>,
    pub active_detector: Option<&'a str>,
    pub active_ocr: Option<&'a str>,
    pub active_inpaint: Option<&'a str>,
}

/// 执行单页 7 阶段并行或分步流水线（Detect / OcrTranslate / Translate / Inpaint）
pub async fn run_single_page(
    db: &Arc<DbManager>,
    page: &PageItem,
    context_window: &[TranslatePageContext],
    cfg: &PageRunConfig<'_>,
) -> AppResult<Vec<String>> {
    if page.page_locked {
        let existing = retry::load(db, &page.id).await?;
        return Ok(existing.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect());
    }
    if let Some(e) = cancel_scope::check_canceled() {
        return Err(e);
    }

    if cfg.only_branch == Some(OnlyBranch::Retypeset) {
        return crate::pipeline::retypeset::run_retypeset_page(db, &page.id).await;
    }

    let raw_rgb = Arc::new(
        tokio::task::spawn_blocking({
            let db_c = db.clone();
            let pid = page.id.clone();
            move || -> AppResult<_> {
                let raw_payload = read_page_raw(&db_c, &pid)?;
                decode_rgb_image(&raw_payload.bytes)
            }
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
        .map_err(|e| {
            let db_c = db.clone();
            let pid = page.id.clone();
            let msg = e.to_string();
            if let Err(we) = mark_page_failed(&db_c, pid.clone(), "detect".into(), msg) {
                log_write_failure(&pid, "detect", "页解码失败后状态未能写入", we);
            }
            e
        })?,
    );

    let sfx_skip = cfg.book.sfx_policy == "skip";
    if cfg.only_branch == Some(OnlyBranch::Detect) {
        let _ = run_detect_only(db, &page.id, &raw_rgb, sfx_skip, cfg).await?;
        return Ok(Vec::new());
    }

    let clean_exists = page
        .clean_image_path
        .as_deref()
        .and_then(|p| db.paths().resolve_clean_image(p))
        .is_some_and(|abs| abs.is_file());

    let previous = retry::load(db, &page.id).await?;
    let failed = retry::marked(&previous, "ocr_failed");
    let partial_ocr = page.error_stage.as_deref() == Some("ocr")
        && previous.iter().any(|r| retry::flag(r, "inpaint_pending"));
    let resume = cfg.retry_only_failed_branch && (!failed.is_empty() || partial_ocr);

    let regions: Vec<RegionItem>;
    let rle_map: HashMap<String, Vec<u8>>;
    let ocr_failed_ids: HashSet<String>;
    let ocr_error_msg: Option<String>;
    let need_detect_ocr: bool;
    match cfg.only_branch {
        Some(OnlyBranch::OcrTranslate) => {
            cfg.hub.release_detector();
            let out = run_ocr_stage(db, &page.id, &raw_rgb, sfx_skip, cfg, previous, HashMap::new(), None, true).await?;
            (need_detect_ocr, regions, rle_map, ocr_failed_ids, ocr_error_msg) = (false, out.regions, out.rle_map, out.ocr_failed_ids, out.ocr_error_msg);
        }
        Some(OnlyBranch::Translate | OnlyBranch::Inpaint) => {
            cfg.hub.release_detector();
            need_detect_ocr = false;
            regions = previous;
            rle_map = HashMap::new();
            ocr_failed_ids = if cfg.only_branch == Some(OnlyBranch::Inpaint) { failed } else { HashSet::new() };
            ocr_error_msg = None;
        }
        Some(OnlyBranch::Detect | OnlyBranch::Retypeset) => unreachable!(),
        Some(OnlyBranch::VisualOnly) | None => {
            need_detect_ocr = resume || !cfg.retry_only_failed_branch
                || matches!(page.status.as_str(), "pending" | "detected")
                || matches!(page.error_stage.as_deref(), Some("detect" | "ocr"));
            if need_detect_ocr {
                let out = run_detect_and_ocr(db, &page.id, &raw_rgb, sfx_skip, cfg, resume.then_some(previous)).await?;
                (regions, rle_map, ocr_failed_ids, ocr_error_msg) = (out.regions, out.rle_map, out.ocr_failed_ids, out.ocr_error_msg);
            } else {
                cfg.hub.release_detector();
                (regions, rle_map, ocr_failed_ids, ocr_error_msg) = (previous, HashMap::new(), failed, None);
            }
        }
    }

    let pending_trans = retry::marked(&regions, "translation_pending");
    let pending_paint = retry::marked(&regions, "inpaint_pending");
    let has_missing_warn = page.error_message.as_deref().is_some_and(|m| m.contains("漏翻"));
    let run_translate = match cfg.only_branch {
        Some(OnlyBranch::OcrTranslate | OnlyBranch::Translate) => true,
        Some(OnlyBranch::Detect | OnlyBranch::Inpaint | OnlyBranch::VisualOnly | OnlyBranch::Retypeset) => false,
        None => need_detect_ocr
            || !pending_trans.is_empty()
            || has_missing_warn
            || !cfg.retry_only_failed_branch
            || !matches!(BranchState::parse(&page.translate_status), BranchState::Done | BranchState::Skipped),
    };
    let run_inpaint = match cfg.only_branch {
        Some(OnlyBranch::Inpaint | OnlyBranch::VisualOnly) => true,
        Some(OnlyBranch::Detect | OnlyBranch::OcrTranslate | OnlyBranch::Translate | OnlyBranch::Retypeset) => false,
        None => need_detect_ocr
            || !cfg.retry_only_failed_branch
            || !matches!(BranchState::parse(&page.inpaint_status), BranchState::Done | BranchState::Skipped)
            || !pending_paint.is_empty()
            || !clean_exists,
    };

    let translate_fut = async {
        if !run_translate {
            return Ok::<(), AppError>(());
        }
        let tr_started = Instant::now();
        report_step("translate", "started", None, Some(&page.id), "文本翻译");
        let target_regions: Vec<&RegionItem> = regions.iter().filter(|r| {
            !ocr_failed_ids.contains(&r.id) && !r.translation_locked && !(sfx_skip && r.is_sfx)
                && !r.source_text.trim().is_empty() && (!r.manual_edited || r.translated_text.trim().is_empty())
                && (!cfg.retry_only_failed_branch || r.translated_text.trim().is_empty() || pending_trans.contains(&r.id)
                    || (pending_trans.is_empty() && has_missing_warn && !r.manual_edited && r.translated_text.trim() == r.source_text.trim()))
        }).collect();
        let to_trans: Vec<TranslateBubbleInput> = target_regions.iter().enumerate()
            .map(|(idx, r)| TranslateBubbleInput { id: r.id.clone(), index: idx, source_text: r.source_text.clone() }).collect();
        if to_trans.is_empty() {
            let res = tokio::task::spawn_blocking({
                let (db_c, pid) = (db.clone(), page.id.clone());
                move || update_page_translate_result(&db_c, pid, BranchState::Skipped, None)
            }).await.map_err(|e| AppError::Channel(e.to_string()))?;
            report_step("translate", "skipped", Some(elapsed_ms_since(tr_started)), Some(&page.id), "无可翻译气泡");
            return res;
        }
        retry::set_flags(db, to_trans.iter().map(|b| b.id.clone()).collect(), &["translation_pending"], true).await?;
        let result = request_page_translation(db, cfg, &raw_rgb, &target_regions, &to_trans, context_window).await;
        match result {
            Ok(parsed) => {
                let (pairs, missing_cnt) = (parsed.translations.into_iter().collect::<Vec<(String, String)>>(), parsed.missing_indices.len());
                let res = tokio::task::spawn_blocking({
                    let (db_c, pid) = (db.clone(), page.id.clone());
                    move || -> AppResult<()> {
                        if missing_cnt > 0 {
                            let msg = format!("部分气泡漏翻（共 {missing_cnt} 处，可重试补翻）");
                            commit_page_translation(&db_c, pid, pairs, BranchState::Failed, Some(msg.clone()))?;
                            return Err(AppError::Validation(msg));
                        }
                        commit_page_translation(&db_c, pid, pairs, BranchState::Done, None)
                    }
                }).await.map_err(|e| AppError::Channel(e.to_string()))?;
                let st = if res.is_ok() { "done" } else { "failed" };
                report_step("translate", st, Some(elapsed_ms_since(tr_started)), Some(&page.id), if res.is_ok() { "文本翻译完成" } else { "部分气泡漏翻" });
                res
            }
            Err(e) => {
                if cancel_scope::is_cancel_error(&e) {
                    // 用户点了停止：在途请求已被丢弃，译文状态保持原样，不算失败
                    report_step("translate", "canceled", Some(elapsed_ms_since(tr_started)), Some(&page.id), "已取消");
                    return Err(e);
                }
                let (msg, db_c, pid) = (format!("翻译失败: {e}"), db.clone(), page.id.clone());
                crate::logging::log_error("pipeline", "translate", &msg, serde_json::json!({ "book_id": cfg.book.id, "page_id": page.id, "page_index": page.page_index + 1 }));
                report_step("translate", "failed", Some(elapsed_ms_since(tr_started)), Some(&page.id), &msg);
                let pid_log = page.id.clone();
                let write_res = tokio::task::spawn_blocking(move || update_page_translate_result(&db_c, pid, BranchState::Failed, Some(msg))).await;
                report_write_outcome(&pid_log, "translate", "翻译失败状态未能写入", write_res);
                Err(e)
            }
        }
    };

    let inpaint_fut = async {
        if !run_inpaint {
            return Ok::<(), AppError>(());
        }
        if let Some(e) = cancel_scope::check_canceled() {
            return Err(e);
        }
        let inp_started = Instant::now();
        report_step("inpaint", "started", None, Some(&page.id), "文字修复");
        let incremental = cfg.retry_only_failed_branch && clean_exists && !pending_paint.is_empty();
        let skip = ocr_failed_ids.clone();
        let paint_regions: Vec<_> = regions.iter().filter(|r| !incremental || pending_paint.contains(&r.id)
            || r.inpaint_locked || skip.contains(&r.id) || (sfx_skip && r.is_sfx)).cloned().collect();
        let painting: Vec<_> = paint_regions.iter()
            .filter(|r| !skip.contains(&r.id) && !r.inpaint_locked && !(sfx_skip && r.is_sfx))
            .map(|r| r.id.clone()).collect();
        retry::set_flags(db, painting.clone(), &["inpaint_pending"], true).await?;
        let (db_cl, hub_cl, reg_cl, active_inp) = (db.clone(), cfg.hub.clone(), cfg.registry.to_vec(), cfg.active_inpaint.map(str::to_string));
        let (book_id, page_id, existing_clean) = (cfg.book.id.clone(), page.id.clone(), page.clean_image_path.clone());
        let (rgb_cl, regions_cl, rle_cl, strat, skip_cl, dil_off) = (
            raw_rgb.clone(), paint_regions, rle_map.clone(), cfg.strategy, skip, cfg.mask_dilate_offset,
        );

        let res = match tokio::task::spawn_blocking(move || {
            let job = PageInpaintJob {
                book_id: &book_id, page_id: &page_id, existing_clean_rel: existing_clean.as_deref(),
                raw_rgb: &rgb_cl, regions: &regions_cl, rle_map: Some(&rle_cl), sfx_skip,
                strategy: strat, mask_dilate_offset: dil_off,
            };
            run_page_inpaint_filtered(&db_cl, &job, None, Some(&skip_cl), || hub_cl.get_inpainter_with_pref(&reg_cl, active_inp.as_deref()))
        }).await {
            Ok(inner) => inner,
            Err(je) => Err(AppError::Channel(format!("擦除任务异常退出: {je}"))),
        };
        if res.is_ok() {
            retry::set_flags(db, painting, &["inpaint_pending"], false).await?;
        }
        let save_res = tokio::task::spawn_blocking({
            let (db_c, pid) = (db.clone(), page.id.clone());
            move || match res {
                Ok(rel) => update_page_inpaint_result(&db_c, pid, BranchState::Done, Some(rel), None),
                Err(e) => {
                    crate::logging::log_error("pipeline", "inpaint", &e.to_string(), serde_json::json!({ "page_id": pid }));
                    // 擦除失败状态写不进去时，页面会停在 inpaint_status=pending；错误本身照样返回给调用方
                    if let Err(we) = update_page_inpaint_result(&db_c, pid.clone(), BranchState::Failed, None, Some(format!("擦除失败: {e}"))) {
                        log_write_failure(&pid, "inpaint", "擦除失败状态未能写入", we);
                    }
                    Err(e)
                }
            }
        }).await.map_err(|e| AppError::Channel(e.to_string()))?;
        report_step("inpaint", if save_res.is_ok() { "done" } else { "failed" }, Some(elapsed_ms_since(inp_started)), Some(&page.id), if save_res.is_ok() { "文字修复完成" } else { "文字修复失败" });
        save_res
    };

    let (tr_res, inp_res) = tokio::join!(translate_fut, inpaint_fut);
    if !ocr_failed_ids.is_empty() {
        let msg = format!("部分气泡 OCR 识别失败（共 {} 处，原像素已保护）：{}", ocr_failed_ids.len(), ocr_error_msg.as_deref().unwrap_or("未知错误"));
        let (db_c, pid, m) = (db.clone(), page.id.clone(), msg.clone());
        let pid_log = page.id.clone();
        let write_res = tokio::task::spawn_blocking(move || repo_regions::mark_partial_ocr_failure(&db_c, pid, m)).await;
        report_write_outcome(&pid_log, "ocr", "部分 OCR 失败状态未能写入", write_res);
        tr_res.and(inp_res)?;
        return Err(AppError::Validation(msg));
    }
    tr_res.and(inp_res)?;

    let save_started = Instant::now();
    report_step("save", "started", None, Some(&page.id), "保存结果");
    let final_regions = retry::load(db, &page.id).await?;
    report_step("save", "done", Some(elapsed_ms_since(save_started)), Some(&page.id), "保存结果完成");
    Ok(final_regions.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect())
}
