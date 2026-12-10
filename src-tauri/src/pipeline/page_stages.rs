use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use crate::ai::color::analyze_region_style;
use crate::ai::traits::ImageBuffer;
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_regions::{
    batch_update_region_ocr_color, mark_page_failed, mark_partial_ocr_failure,
    replace_unlocked_regions, update_page_mid_status, DetectedRegionInsert,
};
use crate::db::DbManager;
use super::retry;
use super::step_progress::{elapsed_ms_since, report_step};
use crate::error::{AppError, AppResult};
use crate::pipeline::mask_utils::crop_region_rgb;
use crate::pipeline::page_runner::PageRunConfig;
use crate::pipeline::region_ops::match_rle_to_saved_regions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnlyBranch {
    Detect,
    OcrTranslate,
    Translate,
    Inpaint,
    VisualOnly,
    Retypeset,
}

impl OnlyBranch {
    /// 解析前端传入的流水线模式字符串（空或 "full" 返回 None 表示完整 7 阶段）
    pub fn parse_mode(mode: Option<&str>) -> AppResult<Option<Self>> {
        match mode.map(str::trim) {
            None | Some("") | Some("full") => Ok(None),
            Some("detect") => Ok(Some(Self::Detect)),
            Some("ocr_translate") => Ok(Some(Self::OcrTranslate)),
            Some("translate") => Ok(Some(Self::Translate)),
            Some("inpaint") => Ok(Some(Self::Inpaint)),
            Some("retypeset") => Ok(Some(Self::Retypeset)),
            Some(other) => Err(AppError::Validation(format!("无效的流水线模式参数: {other}"))),
        }
    }
}

pub(crate) struct DetectOcrOutput {
    pub regions: Vec<RegionItem>,
    pub rle_map: HashMap<String, Vec<u8>>,
    pub ocr_failed_ids: HashSet<String>,
    pub ocr_error_msg: Option<String>,
}

async fn fail_stage(
    db: &Arc<DbManager>,
    page_id: &str,
    stage: &str,
    err: AppError,
    preserve_inpaint: bool,
) -> AppError {
    let db_c = db.clone();
    let pid = page_id.to_string();
    let st = stage.to_string();
    let msg = err.to_string();
    crate::logging::log_error("pipeline", stage, &msg, serde_json::json!({ "page_id": page_id, "preserve_inpaint": preserve_inpaint }));
    let write_error = match tokio::task::spawn_blocking(move || {
        if preserve_inpaint && st == "ocr" {
            mark_partial_ocr_failure(&db_c, pid, msg)
        } else {
            mark_page_failed(&db_c, pid, st, msg)
        }
    })
    .await
    {
        Ok(Ok(_)) => None,
        Ok(Err(e)) => Some(e.to_string()),
        Err(je) => Some(format!("任务异常退出: {je}")),
    };
    if let Some(write_error) = write_error {
        crate::logging::log_error(
            "pipeline",
            "fail_state_write",
            "页面失败状态未能写入，页面可能停留在中间状态",
            serde_json::json!({ "page_id": page_id, "stage": stage, "error": write_error }),
        );
    }
    err
}

/// 仅执行检测阶段：替换未锁定检测框并更新页面状态为 detected（保留检测槽位 5 分钟以供连续检测复用）
pub(crate) async fn run_detect_only(
    db: &Arc<DbManager>,
    page_id: &str,
    raw_rgb: &Arc<ImageBuffer>,
    sfx_skip: bool,
    cfg: &PageRunConfig<'_>,
) -> AppResult<(Vec<RegionItem>, HashMap<String, Vec<u8>>)> {
    let det_started = Instant::now();
    report_step("detect", "started", None, Some(page_id), "文字检测");
    let detector = match cfg.hub.get_detector_with_pref(cfg.registry, cfg.active_detector) {
        Ok(d) => d,
        Err(e) => {
            report_step("detect", "failed", Some(elapsed_ms_since(det_started)), Some(page_id), &e.to_string());
            return Err(fail_stage(db, page_id, "detect", e, false).await);
        }
    };
    detector.set_conf_threshold(cfg.detector_conf_threshold);
    let det_rgb = raw_rgb.clone();
    let lang = cfg.book.language_hint.clone();
    let detected = match tokio::task::spawn_blocking(move || detector.detect(&det_rgb, &lang)).await {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => {
            report_step("detect", "failed", Some(elapsed_ms_since(det_started)), Some(page_id), &e.to_string());
            return Err(fail_stage(db, page_id, "detect", e, false).await);
        }
        Err(je) => {
            let err = AppError::Channel(format!("检测任务异常退出: {je}"));
            report_step("detect", "failed", Some(elapsed_ms_since(det_started)), Some(page_id), &err.to_string());
            return Err(fail_stage(db, page_id, "detect", err, false).await);
        }
    };

    let inserts: Vec<DetectedRegionInsert> = detected.iter().enumerate().map(|(i, d)| DetectedRegionInsert {
        sort_order: i as i64, panel_index: d.panel_index.map(|v| v as i64),
        bbox_x: d.bbox[0] as f64, bbox_y: d.bbox[1] as f64, bbox_w: d.bbox[2] as f64, bbox_h: d.bbox[3] as f64,
        polygon_json: d.polygon.clone().and_then(|p| serde_json::to_string(&p).ok()),
        in_bubble: d.in_bubble, is_sfx: d.is_sfx,
        writing_mode: if cfg.book.language_hint == "ko" || d.bbox[2] > d.bbox[3] * 1.15 { "horizontal" } else { "vertical" }.into(),
    }).collect();

    let saved_regions = tokio::task::spawn_blocking({
        let (db_c, pid) = (db.clone(), page_id.to_string());
        move || replace_unlocked_regions(&db_c, pid, inserts)
    }).await.map_err(|e| AppError::Channel(e.to_string()))??;

    let rle_map = match_rle_to_saved_regions(&detected, &saved_regions);
    retry::save_mask_rles(db, &rle_map).await?;
    tokio::task::spawn_blocking({
        let (db_c, pid) = (db.clone(), page_id.to_string());
        move || update_page_mid_status(&db_c, pid, "detected".into())
    }).await.map_err(|e| AppError::Channel(e.to_string()))??;

    let ids = saved_regions.iter().filter(|r| !r.inpaint_locked && !(sfx_skip && r.is_sfx)).map(|r| r.id.clone()).collect();
    retry::set_flags(db, ids, &["inpaint_pending"], true).await?;
    report_step("detect", "done", Some(elapsed_ms_since(det_started)), Some(page_id), "文字检测完成");
    Ok((saved_regions, rle_map))
}

/// 仅执行 OCR 与颜色分析阶段；`preserve_inpaint_status = true` 时保留页面既有擦除进度与底图状态
pub(crate) async fn run_ocr_stage(
    db: &Arc<DbManager>,
    page_id: &str,
    raw_rgb: &Arc<ImageBuffer>,
    sfx_skip: bool,
    cfg: &PageRunConfig<'_>,
    saved_regions: Vec<RegionItem>,
    rle_map: HashMap<String, Vec<u8>>,
    retry_ids: Option<HashSet<String>>,
    preserve_inpaint_status: bool,
) -> AppResult<DetectOcrOutput> {
    let ocr_targets: Vec<RegionItem> = saved_regions
        .iter()
        .filter(|r| {
            retry_ids.as_ref().is_none_or(|ids| ids.contains(&r.id))
                && !r.region_locked
                && !r.translation_locked
                && !(sfx_skip && r.is_sfx)
                && (!r.manual_edited || r.source_text.trim().is_empty())
        })
        .cloned()
        .collect();

    let mut ocr_failed_ids = HashSet::new();
    let mut ocr_error_msg: Option<String> = None;

    if !ocr_targets.is_empty() {
        let ocr_started = Instant::now();
        report_step("ocr", "started", None, Some(page_id), "文字识别");
        let ids = ocr_targets.iter().map(|r| r.id.clone()).collect();
        retry::set_flags(db, ids, &["ocr_failed", "translation_pending"], true).await?;
        let ocr = match cfg.hub.get_ocr_with_pref(cfg.registry, cfg.active_ocr) {
            Ok(o) => o,
            Err(e) => {
                report_step("ocr", "failed", Some(elapsed_ms_since(ocr_started)), Some(page_id), &e.to_string());
                return Err(fail_stage(db, page_id, "ocr", e, preserve_inpaint_status).await);
            }
        };

        let crops: Vec<_> = ocr_targets
            .iter()
            .map(|r| crop_region_rgb(raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], 6))
            .collect();
        let lang_clone = cfg.book.language_hint.clone();
        let checked = match tokio::task::spawn_blocking(move || ocr.recognize_batch_checked(&crops, &lang_clone)).await {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                report_step("ocr", "failed", Some(elapsed_ms_since(ocr_started)), Some(page_id), &e.to_string());
                return Err(fail_stage(db, page_id, "ocr", e, preserve_inpaint_status).await);
            }
            Err(je) => {
                let err = AppError::Channel(format!("OCR 任务异常退出: {je}"));
                report_step("ocr", "failed", Some(elapsed_ms_since(ocr_started)), Some(page_id), &err.to_string());
                return Err(fail_stage(db, page_id, "ocr", err, preserve_inpaint_status).await);
            }
        };

        if checked.len() != ocr_targets.len() {
            let err = AppError::Validation("OCR 返回框数不匹配".into());
            report_step("ocr", "failed", Some(elapsed_ms_since(ocr_started)), Some(page_id), &err.to_string());
            return Err(fail_stage(db, page_id, "ocr", err, preserve_inpaint_status).await);
        }
        report_step("ocr", "done", Some(elapsed_ms_since(ocr_started)), Some(page_id), "文字识别完成");

        let color_started = Instant::now();
        report_step("color", "started", None, Some(page_id), "颜色分析");
        let mut updates = Vec::new();
        for (r, res) in ocr_targets.iter().zip(checked.into_iter()) {
            match res.and_then(|txt| if txt.trim().is_empty() { Err("OCR 返回空白文本".to_owned()) } else { Ok(txt) }) {
                Ok(txt) => {
                    let style = analyze_region_style(
                        raw_rgb,
                        [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32],
                        &cfg.book.language_hint,
                    );
                    updates.push((r.id.clone(), txt, style.text_color, style.stroke_color, style.bg_color, style.font_size, style.writing_mode));
                }
                Err(msg) => {
                    ocr_failed_ids.insert(r.id.clone());
                    if ocr_error_msg.is_none() { ocr_error_msg = Some(msg); }
                }
            }
        }
        if updates.is_empty() {
            report_step("color", "failed", Some(elapsed_ms_since(color_started)), Some(page_id), "OCR 无有效文本");
            let e = AppError::Validation("OCR 引擎未能识别出任何有效文本（可能显存不足或模型异常）".to_string());
            return Err(fail_stage(db, page_id, "ocr", e, preserve_inpaint_status).await);
        }
        tokio::task::spawn_blocking({
            let db_c = db.clone();
            move || batch_update_region_ocr_color(&db_c, updates)
        }).await.map_err(|e| AppError::Channel(e.to_string()))??;
        report_step("color", "done", Some(elapsed_ms_since(color_started)), Some(page_id), "颜色分析完成");
    } else {
        report_step("ocr", "skipped", Some(0), Some(page_id), "无待识别气泡");
        report_step("color", "skipped", Some(0), Some(page_id), "无待分析气泡");
    }

    if !preserve_inpaint_status {
        tokio::task::spawn_blocking({
            let db_c = db.clone();
            let pid = page_id.to_string();
            move || update_page_mid_status(&db_c, pid, "ocr_done".into())
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    }

    let regions = retry::load(db, page_id).await?;
    ocr_failed_ids.extend(retry::marked(&regions, "ocr_failed"));
    Ok(DetectOcrOutput {
        regions,
        rle_map,
        ocr_failed_ids,
        ocr_error_msg,
    })
}

/// 执行阶段 1-3（检测 + 分框 + OCR + 颜色采样），局部 OCR 失败仅跳过对应框保护原像素
pub(crate) async fn run_detect_and_ocr(
    db: &Arc<DbManager>,
    page_id: &str,
    raw_rgb: &Arc<ImageBuffer>,
    sfx_skip: bool,
    cfg: &PageRunConfig<'_>,
    resume: Option<Vec<RegionItem>>,
) -> AppResult<DetectOcrOutput> {
    let retry_ids = resume.as_ref().map(|rs| retry::marked(rs, "ocr_failed"));
    let (saved_regions, rle_map) = match resume {
        Some(saved) => {
            cfg.hub.release_detector();
            (saved, HashMap::new())
        }
        None => run_detect_only(db, page_id, raw_rgb, sfx_skip, cfg).await?,
    };
    run_ocr_stage(db, page_id, raw_rgb, sfx_skip, cfg, saved_regions, rle_map, retry_ids, false).await
}
