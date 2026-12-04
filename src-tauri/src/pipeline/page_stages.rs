use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ai::color::analyze_region_style;
use crate::ai::traits::ImageBuffer;
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_regions::{
    batch_update_region_ocr_color, mark_page_failed, replace_unlocked_regions,
    update_page_mid_status, DetectedRegionInsert,
};
use crate::db::{repo_regions, DbManager};
use crate::error::{AppError, AppResult};
use crate::pipeline::mask_utils::crop_region_rgb;
use crate::pipeline::page_runner::PageRunConfig;
use crate::pipeline::region_ops::match_rle_to_saved_regions;

pub(crate) struct DetectOcrOutput {
    pub regions: Vec<RegionItem>,
    pub rle_map: HashMap<String, Vec<u8>>,
    pub ocr_failed_ids: HashSet<String>,
    pub ocr_error_msg: Option<String>,
}

async fn fail_stage(db: &Arc<DbManager>, page_id: &str, stage: &str, err: AppError) -> AppError {
    let db_c = db.clone();
    let pid = page_id.to_string();
    let st = stage.to_string();
    let msg = err.to_string();
    let _ = tokio::task::spawn_blocking(move || mark_page_failed(&db_c, pid, st, msg)).await;
    err
}

fn mark_regions_ocr_failed(db: &DbManager, region_ids: Vec<String>) -> AppResult<()> {
    if region_ids.is_empty() {
        return Ok(());
    }
    db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut q = tx.prepare("SELECT style_json FROM regions WHERE id = ?1")?;
            let mut u = tx.prepare("UPDATE regions SET style_json = ?1 WHERE id = ?2")?;
            for rid in region_ids {
                let raw: String = q.query_row([&rid], |r| r.get(0)).unwrap_or_else(|_| "{}".to_string());
                let mut map = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).unwrap_or_default();
                map.insert("ocr_failed".to_string(), serde_json::Value::Bool(true));
                let next = serde_json::Value::Object(map).to_string();
                u.execute(rusqlite::params![next, rid])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

/// 执行阶段 1-3（检测 + 分框 + OCR + 颜色采样），局部 OCR 失败仅跳过对应框保护原像素
pub(crate) async fn run_detect_and_ocr(
    db: &Arc<DbManager>,
    page_id: &str,
    raw_rgb: &Arc<ImageBuffer>,
    sfx_skip: bool,
    cfg: &PageRunConfig<'_>,
) -> AppResult<DetectOcrOutput> {
    let detector = match cfg.hub.get_detector_with_pref(cfg.registry, cfg.active_detector) {
        Ok(d) => d,
        Err(e) => return Err(fail_stage(db, page_id, "detect", e).await),
    };
    let det_rgb = raw_rgb.clone();
    let lang = cfg.book.language_hint.clone();
    let detected = match tokio::task::spawn_blocking(move || detector.detect(&det_rgb, &lang)).await {
        Ok(Ok(d)) => d,
        Ok(Err(e)) => return Err(fail_stage(db, page_id, "detect", e).await),
        Err(je) => {
            return Err(fail_stage(db, page_id, "detect", AppError::Channel(format!("检测任务异常退出: {je}"))).await);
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

    let saved_regions = tokio::task::spawn_blocking({
        let db_c = db.clone();
        let pid = page_id.to_string();
        move || replace_unlocked_regions(&db_c, pid, inserts)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    let rle_map = match_rle_to_saved_regions(&detected, &saved_regions);
    tokio::task::spawn_blocking({
        let db_c = db.clone();
        let pid = page_id.to_string();
        move || update_page_mid_status(&db_c, pid, "detected".into())
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    cfg.hub.release_detector();

    let ocr = match cfg.hub.get_ocr_with_pref(cfg.registry, cfg.active_ocr) {
        Ok(o) => o,
        Err(e) => return Err(fail_stage(db, page_id, "ocr", e).await),
    };
    let ocr_targets: Vec<RegionItem> = saved_regions
        .iter()
        .filter(|r| {
            !r.region_locked
                && !r.translation_locked
                && !(sfx_skip && r.is_sfx)
                && (!r.manual_edited || r.source_text.trim().is_empty())
        })
        .cloned()
        .collect();

    let mut ocr_failed_ids = HashSet::new();
    let mut ocr_error_msg: Option<String> = None;

    if !ocr_targets.is_empty() {
        let crops: Vec<_> = ocr_targets
            .iter()
            .map(|r| crop_region_rgb(raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], 6))
            .collect();
        let lang_clone = cfg.book.language_hint.clone();
        let checked = match tokio::task::spawn_blocking(move || ocr.recognize_batch_checked(&crops, &lang_clone)).await {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => return Err(fail_stage(db, page_id, "ocr", e).await),
            Err(je) => {
                return Err(fail_stage(db, page_id, "ocr", AppError::Channel(format!("OCR 任务异常退出: {je}"))).await);
            }
        };

        let mut any_non_empty = false;
        let mut updates = Vec::new();
        for (r, res) in ocr_targets.iter().zip(checked.into_iter()) {
            match res {
                Ok(txt) => {
                    if !txt.trim().is_empty() {
                        any_non_empty = true;
                    }
                    let style = analyze_region_style(
                        raw_rgb,
                        [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32],
                        &cfg.book.language_hint,
                    );
                    updates.push((r.id.clone(), txt, style.text_color, style.stroke_color, style.bg_color, style.font_size, style.writing_mode));
                }
                Err(msg) => {
                    ocr_failed_ids.insert(r.id.clone());
                    if ocr_error_msg.is_none() {
                        ocr_error_msg = Some(msg);
                    }
                }
            }
        }
        if !any_non_empty {
            let e = AppError::Validation("OCR 引擎未能识别出任何有效文本（可能显存不足或模型异常）".to_string());
            return Err(fail_stage(db, page_id, "ocr", e).await);
        }
        if !ocr_failed_ids.is_empty() {
            let ids_vec: Vec<String> = ocr_failed_ids.iter().cloned().collect();
            tokio::task::spawn_blocking({
                let db_c = db.clone();
                move || mark_regions_ocr_failed(&db_c, ids_vec)
            })
            .await
            .map_err(|e| AppError::Channel(e.to_string()))??;
        }
        if !updates.is_empty() {
            tokio::task::spawn_blocking({
                let db_c = db.clone();
                move || batch_update_region_ocr_color(&db_c, updates)
            })
            .await
            .map_err(|e| AppError::Channel(e.to_string()))??;
        }
    }

    tokio::task::spawn_blocking({
        let db_c = db.clone();
        let pid = page_id.to_string();
        move || update_page_mid_status(&db_c, pid, "ocr_done".into())
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    let regions = tokio::task::spawn_blocking({
        let db_c = db.clone();
        let pid = page_id.to_string();
        move || repo_regions::list_page_regions(&db_c, &pid)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    Ok(DetectOcrOutput { regions, rle_map, ocr_failed_ids, ocr_error_msg })
}
