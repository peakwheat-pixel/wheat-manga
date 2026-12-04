use std::collections::HashMap;
use std::sync::Arc;

use reqwest::Client;

use crate::ai::color::analyze_region_style;
use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::InpaintStrategy;
use crate::ai::translate::{
    translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput, TranslatePageContext,
};
use crate::db::models::{BookSummary, PageItem, PromptTemplateItem};
use crate::db::models_pipeline::{GlossaryTermItem, RegionItem};
use crate::db::repo_regions::{
    batch_update_region_ocr_color, batch_update_region_translations, mark_page_failed,
    replace_unlocked_regions, update_page_inpaint_result, update_page_mid_status,
    update_page_translate_result, BranchState, DetectedRegionInsert,
};
use crate::db::{repo_regions, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{
    crop_region_rgb, decode_rgb_image, run_page_inpaint, PageInpaintJob,
};
use crate::pipeline::region_ops::match_rle_to_saved_regions;
use crate::pipeline::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnlyBranch {
    Inpaint,
}

#[derive(Clone, Copy)]
pub struct PageRunConfig<'a> {
    pub book: &'a BookSummary,
    pub registry: &'a [ModelPluginInfo],
    pub hub: &'a Arc<EngineHub>,
    pub client: &'a Client,
    pub llm_cfg: &'a LlmEndpointConfig,
    pub template: &'a PromptTemplateItem,
    pub glossary: &'a [GlossaryTermItem],
    pub strategy: InpaintStrategy,
    pub retry_only_failed_branch: bool,
    pub only_branch: Option<OnlyBranch>,
    pub active_detector: Option<&'a str>,
    pub active_ocr: Option<&'a str>,
    pub active_inpaint: Option<&'a str>,
}

/// 执行单页 7 阶段并行流水线（支持 only_branch 仅补擦除、OCR 全空失败拦截、JoinError/漏翻落盘及 manual_edited 保护）
pub async fn run_single_page(
    db: &Arc<DbManager>,
    page: &PageItem,
    context_window: &[TranslatePageContext],
    cfg: &PageRunConfig<'_>,
) -> AppResult<Vec<String>> {
    if page.page_locked {
        let existing = repo_regions::list_page_regions(db, &page.id)?;
        return Ok(existing.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect());
    }

    let raw_payload = read_page_raw(db, &page.id).map_err(|e| {
        let _ = mark_page_failed(db, page.id.clone(), "detect".into(), e.to_string());
        e
    })?;
    let raw_rgb = Arc::new(decode_rgb_image(&raw_payload.bytes).map_err(|e| {
        let _ = mark_page_failed(db, page.id.clone(), "detect".into(), e.to_string());
        e
    })?);
    let sfx_skip = cfg.book.sfx_policy == "skip";
    let clean_exists = page
        .clean_image_path
        .as_deref()
        .and_then(|p| db.paths().resolve_clean_image(p))
        .is_some_and(|abs| abs.is_file());

    let only_inpaint = cfg.only_branch == Some(OnlyBranch::Inpaint);
    let need_detect_ocr = !only_inpaint
        && (!cfg.retry_only_failed_branch
            || matches!(page.status.as_str(), "pending" | "detected")
            || matches!(page.error_stage.as_deref(), Some("detect" | "ocr")));

    let mut rle_map: HashMap<String, Vec<u8>> = HashMap::new();
    let regions = if need_detect_ocr {
        let detector = cfg.hub.get_detector_with_pref(cfg.registry, cfg.active_detector).map_err(|e| {
            let _ = mark_page_failed(db, page.id.clone(), "detect".into(), e.to_string());
            e
        })?;
        let det_rgb = raw_rgb.clone();
        let lang = cfg.book.language_hint.clone();
        let detected = match tokio::task::spawn_blocking(move || detector.detect(&det_rgb, &lang)).await {
            Ok(Ok(d)) => d,
            Ok(Err(e)) => {
                let _ = mark_page_failed(db, page.id.clone(), "detect".into(), e.to_string());
                return Err(e);
            }
            Err(je) => {
                let e = AppError::Channel(format!("检测任务异常退出: {je}"));
                let _ = mark_page_failed(db, page.id.clone(), "detect".into(), e.to_string());
                return Err(e);
            }
        };

        let inserts: Vec<DetectedRegionInsert> = detected
            .iter()
            .enumerate()
            .map(|(i, d)| DetectedRegionInsert {
                sort_order: i as i64,
                panel_index: d.panel_index.map(|v| v as i64),
                bbox_x: d.bbox[0] as f64,
                bbox_y: d.bbox[1] as f64,
                bbox_w: d.bbox[2] as f64,
                bbox_h: d.bbox[3] as f64,
                polygon_json: d.polygon.clone().and_then(|p| serde_json::to_string(&p).ok()),
                in_bubble: d.in_bubble,
                is_sfx: d.is_sfx,
                writing_mode: if cfg.book.language_hint == "ko" || d.bbox[2] > d.bbox[3] * 1.15 { "horizontal" } else { "vertical" }.into(),
            })
            .collect();
        let saved_regions = replace_unlocked_regions(db, page.id.clone(), inserts)?;
        rle_map = match_rle_to_saved_regions(&detected, &saved_regions);
        update_page_mid_status(db, page.id.clone(), "detected".into())?;

        // 加载 OCR 前先释放检测 Session，防止与 OCR 叠加超越 3-4GB 显存预算
        cfg.hub.release_detector();

        let ocr = cfg.hub.get_ocr_with_pref(cfg.registry, cfg.active_ocr).map_err(|e| {
            let _ = mark_page_failed(db, page.id.clone(), "ocr".into(), e.to_string());
            e
        })?;
        let ocr_targets: Vec<&RegionItem> = saved_regions
            .iter()
            .filter(|r| {
                !r.region_locked
                    && !r.translation_locked
                    && !(sfx_skip && r.is_sfx)
                    && (!r.manual_edited || r.source_text.trim().is_empty())
            })
            .collect();
        if !ocr_targets.is_empty() {
            let crops: Vec<_> = ocr_targets
                .iter()
                .map(|r| crop_region_rgb(&raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], 6))
                .collect();
            let lang_clone = cfg.book.language_hint.clone();
            let texts = match tokio::task::spawn_blocking(move || ocr.recognize_batch(&crops, &lang_clone)).await {
                Ok(Ok(t)) => t,
                Ok(Err(e)) => {
                    let _ = mark_page_failed(db, page.id.clone(), "ocr".into(), e.to_string());
                    return Err(e);
                }
                Err(je) => {
                    let e = AppError::Channel(format!("OCR 任务异常退出: {je}"));
                    let _ = mark_page_failed(db, page.id.clone(), "ocr".into(), e.to_string());
                    return Err(e);
                }
            };
            if texts.iter().all(|t| t.trim().is_empty()) {
                let e = AppError::Validation("OCR 引擎未能识别出任何有效文本（可能显存不足或模型异常）".to_string());
                let _ = mark_page_failed(db, page.id.clone(), "ocr".into(), e.to_string());
                return Err(e);
            }
            let ocr_updates: Vec<_> = ocr_targets
                .into_iter()
                .zip(texts.into_iter())
                .map(|(r, txt)| {
                    let style = analyze_region_style(&raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], &cfg.book.language_hint);
                    (r.id.clone(), txt, style.text_color, style.stroke_color, style.bg_color, style.font_size, style.writing_mode)
                })
                .collect();
            batch_update_region_ocr_color(db, ocr_updates)?;
        }
        update_page_mid_status(db, page.id.clone(), "ocr_done".into())?;
        repo_regions::list_page_regions(db, &page.id)?
    } else {
        cfg.hub.release_detector();
        repo_regions::list_page_regions(db, &page.id)?
    };

    let run_translate = !only_inpaint
        && (need_detect_ocr
            || !cfg.retry_only_failed_branch
            || !matches!(BranchState::parse(&page.translate_status), BranchState::Done | BranchState::Skipped));
    let run_inpaint = only_inpaint
        || need_detect_ocr
        || !cfg.retry_only_failed_branch
        || !matches!(BranchState::parse(&page.inpaint_status), BranchState::Done | BranchState::Skipped)
        || !clean_exists;

    // 5A 翻译分支：完成即刻独立落盘 translate_status（严格跳过 translation_locked 与 manual_edited）
    let translate_fut = async {
        if !run_translate {
            return Ok::<(), AppError>(());
        }
        let target_regions: Vec<&RegionItem> = regions
            .iter()
            .filter(|r| {
                !r.translation_locked
                    && !(sfx_skip && r.is_sfx)
                    && !r.source_text.trim().is_empty()
                    && (!r.manual_edited || r.translated_text.trim().is_empty())
            })
            .collect();
        let to_trans: Vec<TranslateBubbleInput> = target_regions
            .iter()
            .enumerate()
            .map(|(idx, r)| TranslateBubbleInput { id: r.id.clone(), index: idx, source_text: r.source_text.clone() })
            .collect();
        if to_trans.is_empty() {
            return update_page_translate_result(db, page.id.clone(), BranchState::Skipped, None);
        }
        let vlm_img = cfg.llm_cfg.vlm_enabled.then(|| {
            let labels: Vec<VlmBoxLabel> = target_regions
                .iter()
                .enumerate()
                .map(|(idx, r)| VlmBoxLabel { index: idx, bbox: [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32] })
                .collect();
            render_numbered_boxes(&raw_rgb, &labels)
        }).flatten();
        match translate_page_bubbles(cfg.client, cfg.llm_cfg, cfg.template, cfg.glossary, context_window, &to_trans, vlm_img.as_ref()).await {
            Ok(parsed) => {
                let pairs: Vec<(String, String)> = parsed.translations.into_iter().collect();
                if let Err(e) = batch_update_region_translations(db, pairs, false) {
                    let _ = update_page_translate_result(db, page.id.clone(), BranchState::Failed, Some(format!("写回译文失败: {e}")));
                    return Err(e);
                }
                let warn = (!parsed.missing_indices.is_empty()).then(|| {
                    format!("部分气泡漏翻已保留原文（共 {} 处，可重试补翻）", parsed.missing_indices.len())
                });
                update_page_translate_result(db, page.id.clone(), BranchState::Done, warn)
            }
            Err(e) => {
                let _ = update_page_translate_result(db, page.id.clone(), BranchState::Failed, Some(format!("翻译失败: {e}")));
                Err(e)
            }
        }
    };

    // 5B 擦除分支：惰性加载 LaMa，异常或 JoinError 均独立落盘 inpaint_status = 'failed'
    let inpaint_fut = async {
        if !run_inpaint {
            return Ok::<(), AppError>(());
        }
        let db_cl = db.clone();
        let hub_cl = cfg.hub.clone();
        let reg_cl = cfg.registry.to_vec();
        let active_inp = cfg.active_inpaint.map(str::to_string);
        let (book_id, page_id, existing_clean) = (cfg.book.id.clone(), page.id.clone(), page.clean_image_path.clone());
        let (rgb_cl, regions_cl, rle_cl, strat) = (raw_rgb.clone(), regions.clone(), rle_map.clone(), cfg.strategy);

        let join_res = tokio::task::spawn_blocking(move || {
            let job = PageInpaintJob {
                book_id: &book_id,
                page_id: &page_id,
                existing_clean_rel: existing_clean.as_deref(),
                raw_rgb: &rgb_cl,
                regions: &regions_cl,
                rle_map: Some(&rle_cl),
                sfx_skip,
                strategy: strat,
            };
            run_page_inpaint(&db_cl, &job, || hub_cl.get_inpainter_with_pref(&reg_cl, active_inp.as_deref()))
        })
        .await;

        let res = match join_res {
            Ok(inner) => inner,
            Err(je) => Err(AppError::Channel(format!("擦除任务异常退出: {je}"))),
        };
        match res {
            Ok(rel) => update_page_inpaint_result(db, page.id.clone(), BranchState::Done, Some(rel), None),
            Err(e) => {
                let _ = update_page_inpaint_result(db, page.id.clone(), BranchState::Failed, None, Some(format!("擦除失败: {e}")));
                Err(e)
            }
        }
    };

    let (tr_res, inp_res) = tokio::join!(translate_fut, inpaint_fut);
    tr_res.and(inp_res)?;

    let final_regions = repo_regions::list_page_regions(db, &page.id)?;
    Ok(final_regions.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect())
}
