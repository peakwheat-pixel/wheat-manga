use std::collections::HashMap;
use std::sync::Arc;

use reqwest::Client;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::InpaintStrategy;
use crate::ai::translate::{
    translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput, TranslatePageContext,
};
use crate::db::models::{BookSummary, PageItem, PromptTemplateItem};
use crate::db::models_pipeline::{GlossaryTermItem, RegionItem};
use crate::db::repo_regions::{
    commit_page_translation, mark_page_failed, update_page_inpaint_result,
    update_page_translate_result, BranchState,
};
use crate::db::{repo_regions, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint_filtered, PageInpaintJob};
use crate::pipeline::page_stages::run_detect_and_ocr;
use super::retry;
use crate::pipeline::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnlyBranch {
    Inpaint,
}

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
    pub retry_only_failed_branch: bool,
    pub only_branch: Option<OnlyBranch>,
    pub active_detector: Option<&'a str>,
    pub active_ocr: Option<&'a str>,
    pub active_inpaint: Option<&'a str>,
}

/// 执行单页 7 阶段并行流水线（局部 OCR 失败保护原像素、漏翻标记可重试、异步分支状态不阻塞 Tokio 线程）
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
            let _ = mark_page_failed(&db_c, pid, "detect".into(), msg);
            e
        })?,
    );

    let sfx_skip = cfg.book.sfx_policy == "skip";
    let clean_exists = page
        .clean_image_path
        .as_deref()
        .and_then(|p| db.paths().resolve_clean_image(p))
        .is_some_and(|abs| abs.is_file());

    let only_inpaint = cfg.only_branch == Some(OnlyBranch::Inpaint);
    let previous = retry::load(db, &page.id).await?;
    let failed = retry::marked(&previous, "ocr_failed");
    let partial_ocr = page.error_stage.as_deref() == Some("ocr")
        && previous.iter().any(|r| retry::flag(r, "inpaint_pending"));
    let resume = cfg.retry_only_failed_branch && (!failed.is_empty() || partial_ocr);
    let need_detect_ocr = !only_inpaint && (resume || !cfg.retry_only_failed_branch
        || matches!(page.status.as_str(), "pending" | "detected")
        || matches!(page.error_stage.as_deref(), Some("detect" | "ocr")));
    let (regions, rle_map, ocr_failed_ids, ocr_error_msg) = if need_detect_ocr {
        let out = run_detect_and_ocr(db, &page.id, &raw_rgb, sfx_skip, cfg, resume.then_some(previous)).await?;
        (out.regions, out.rle_map, out.ocr_failed_ids, out.ocr_error_msg)
    } else {
        cfg.hub.release_detector();
        (previous, HashMap::new(), failed, None)
    };
    let pending_trans = retry::marked(&regions, "translation_pending");
    let pending_paint = retry::marked(&regions, "inpaint_pending");
    let has_missing_warn = page.error_message.as_deref().is_some_and(|m| m.contains("漏翻"));
    let run_translate = !only_inpaint
        && (need_detect_ocr
            || !pending_trans.is_empty()
            || has_missing_warn
            || !cfg.retry_only_failed_branch
            || !matches!(BranchState::parse(&page.translate_status), BranchState::Done | BranchState::Skipped));
    let run_inpaint = only_inpaint
        || need_detect_ocr
        || !cfg.retry_only_failed_branch
        || !matches!(BranchState::parse(&page.inpaint_status), BranchState::Done | BranchState::Skipped)
        || !pending_paint.is_empty() || !clean_exists;

    // 5A 翻译分支：部分漏翻标记为 Failed 以便重试精准补翻；异步写库经 spawn_blocking
    let translate_fut = async {
        if !run_translate {
            return Ok::<(), AppError>(());
        }
        let target_regions: Vec<&RegionItem> = regions
            .iter()
            .filter(|r| {
                !ocr_failed_ids.contains(&r.id) && !r.translation_locked
                    && !(sfx_skip && r.is_sfx)
                    && !r.source_text.trim().is_empty()
                    && (!r.manual_edited || r.translated_text.trim().is_empty())
                    && (!cfg.retry_only_failed_branch
                        || r.translated_text.trim().is_empty()
                        || pending_trans.contains(&r.id)
                        || (pending_trans.is_empty() && has_missing_warn && !r.manual_edited && r.translated_text.trim() == r.source_text.trim()))
            })
            .collect();
        let to_trans: Vec<TranslateBubbleInput> = target_regions
            .iter()
            .enumerate()
            .map(|(idx, r)| TranslateBubbleInput { id: r.id.clone(), index: idx, source_text: r.source_text.clone() })
            .collect();
        if to_trans.is_empty() {
            return tokio::task::spawn_blocking({
                let db_c = db.clone();
                let pid = page.id.clone();
                move || update_page_translate_result(&db_c, pid, BranchState::Skipped, None)
            })
            .await
            .map_err(|e| AppError::Channel(e.to_string()))?;
        }
        retry::set_flags(db, to_trans.iter().map(|b| b.id.clone()).collect(), &["translation_pending"], true).await?;
        // 仅在确有待翻气泡时读取供应商授权。纯擦除和仅补底图不会触碰凭据。
        let result = async {
            let loaded;
            let (llm, template) = match cfg.translation {
                TranslationSource::Resolved(llm, template) => (llm, template),
                TranslationSource::Stored { provider_id, template_id } => {
                    let db = db.clone();
                    let provider = provider_id.map(str::to_owned);
                    let template = template_id.map(str::to_owned);
                    loaded = tokio::task::spawn_blocking(move || -> AppResult<_> {
                        Ok((super::region_ops::resolve_llm_config(&db, provider.as_deref())?,
                            super::region_ops::resolve_template(&db, template.as_deref())?))
                    }).await.map_err(|e| AppError::Channel(e.to_string()))??;
                    (&loaded.0, &loaded.1)
                }
            };
            let vlm_img = llm.vlm_enabled.then(|| {
                let labels: Vec<VlmBoxLabel> = target_regions.iter().enumerate()
                    .map(|(index, r)| VlmBoxLabel { index, bbox: [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32] })
                    .collect();
                render_numbered_boxes(&raw_rgb, &labels)
            }).flatten();
            translate_page_bubbles(cfg.client, llm, template, cfg.glossary, context_window, &to_trans, vlm_img.as_ref()).await
        }.await;
        match result {
            Ok(parsed) => {
                let pairs: Vec<(String, String)> = parsed.translations.into_iter().collect();
                let missing_cnt = parsed.missing_indices.len();
                let res = tokio::task::spawn_blocking({
                    let db_c = db.clone();
                    let pid = page.id.clone();
                    move || -> AppResult<()> {
                        if missing_cnt > 0 {
                            let msg = format!("部分气泡漏翻（共 {missing_cnt} 处，可重试补翻）");
                            commit_page_translation(&db_c, pid, pairs, BranchState::Failed, Some(msg.clone()))?;
                            return Err(AppError::Validation(msg));
                        }
                        commit_page_translation(&db_c, pid, pairs, BranchState::Done, None)
                    }
                })
                .await
                .map_err(|e| AppError::Channel(e.to_string()))?;
                res
            }
            Err(e) => {
                let msg = format!("翻译失败: {e}");
                let _ = tokio::task::spawn_blocking({
                    let db_c = db.clone();
                    let pid = page.id.clone();
                    move || update_page_translate_result(&db_c, pid, BranchState::Failed, Some(msg))
                })
                .await;
                Err(e)
            }
        }
    };

    // 5B 擦除分支：局部 OCR 失败框传入 skip_region_ids 保护原像素
    let inpaint_fut = async {
        if !run_inpaint {
            return Ok::<(), AppError>(());
        }
        let incremental = cfg.retry_only_failed_branch && clean_exists && !pending_paint.is_empty();
        let skip = ocr_failed_ids.clone();
        // 已完成的邻框不再推理，但其膨胀区也不能挡住本次补擦的失败框。
        let paint_regions: Vec<_> = regions.iter().filter(|r| !incremental || pending_paint.contains(&r.id)
            || r.inpaint_locked || skip.contains(&r.id) || (sfx_skip && r.is_sfx)).cloned().collect();
        let painting: Vec<_> = paint_regions.iter()
            .filter(|r| !skip.contains(&r.id) && !r.inpaint_locked && !(sfx_skip && r.is_sfx))
            .map(|r| r.id.clone()).collect();
        retry::set_flags(db, painting.clone(), &["inpaint_pending"], true).await?;
        let db_cl = db.clone();
        let hub_cl = cfg.hub.clone();
        let reg_cl = cfg.registry.to_vec();
        let active_inp = cfg.active_inpaint.map(str::to_string);
        let (book_id, page_id, existing_clean) = (cfg.book.id.clone(), page.id.clone(), page.clean_image_path.clone());
        let (rgb_cl, regions_cl, rle_cl, strat, skip_cl) =
            (raw_rgb.clone(), paint_regions, rle_map.clone(), cfg.strategy, skip);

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
            run_page_inpaint_filtered(&db_cl, &job, None, Some(&skip_cl), || {
                hub_cl.get_inpainter_with_pref(&reg_cl, active_inp.as_deref())
            })
        })
        .await;

        let res = match join_res {
            Ok(inner) => inner,
            Err(je) => Err(AppError::Channel(format!("擦除任务异常退出: {je}"))),
        };
        if res.is_ok() {
            retry::set_flags(db, painting, &["inpaint_pending"], false).await?;
        }
        tokio::task::spawn_blocking({
            let db_c = db.clone();
            let pid = page.id.clone();
            move || match res {
                Ok(rel) => update_page_inpaint_result(&db_c, pid, BranchState::Done, Some(rel), None),
                Err(e) => {
                    let _ = update_page_inpaint_result(&db_c, pid, BranchState::Failed, None, Some(format!("擦除失败: {e}")));
                    Err(e)
                }
            }
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
    };

    let (tr_res, inp_res) = tokio::join!(translate_fut, inpaint_fut);
    if !ocr_failed_ids.is_empty() {
        let msg = format!(
            "部分气泡 OCR 识别失败（共 {} 处，原像素已保护）：{}",
            ocr_failed_ids.len(),
            ocr_error_msg.as_deref().unwrap_or("未知错误")
        );
        let _ = tokio::task::spawn_blocking({
            let db_c = db.clone();
            let pid = page.id.clone();
            let m = msg.clone();
            move || repo_regions::mark_partial_ocr_failure(&db_c, pid, m)
        })
        .await;
        tr_res.and(inp_res)?;
        return Err(AppError::Validation(msg));
    }
    tr_res.and(inp_res)?;

    let final_regions = retry::load(db, &page.id).await?;
    Ok(final_regions.into_iter().map(|r| r.source_text).filter(|s| !s.is_empty()).collect())
}
