use std::sync::Arc;

use chrono::Utc;
use rusqlite::params;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::OcrEngine;
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_regions::get_region;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{crop_region_rgb, decode_rgb_image};
use crate::pipeline::region_ops::resolve_active_models;

/// 单框 OCR 识别核心逻辑：裁切目标区域原图并调用指定 OcrEngine 写回 `regions.source_text`
pub async fn ocr_single_region_with<F>(
    db: &Arc<DbManager>,
    region_id: &str,
    resolve_ocr: F,
) -> AppResult<RegionItem>
where
    F: FnOnce(Option<&str>) -> AppResult<Arc<dyn OcrEngine>> + Send + 'static,
{
    let rid = region_id.to_string();
    let db_r = db.clone();
    let (target, lang_hint, raw, act_ocr) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let target = get_region(&db_r, &rid)?
            .ok_or_else(|| AppError::NotFound("未找到目标气泡".to_string()))?;
        if target.region_locked {
            return Err(AppError::Validation("该气泡已锁定位置/区域（region_locked），请先解锁".to_string()));
        }
        let (lang_hint, page_locked): (String, bool) = db_r.read(|c| {
            c.query_row(
                "SELECT b.language_hint, p.page_locked
                 FROM pages p JOIN books b ON b.id = p.book_id
                 WHERE p.id = ?1",
                params![target.page_id],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .map_err(AppError::from)
        })?;
        if page_locked {
            return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
        }
        let raw = decode_rgb_image(&read_page_raw(&db_r, &target.page_id)?.bytes)?;
        let (_, act_ocr, _) = resolve_active_models(&db_r);
        Ok((target, lang_hint, raw, act_ocr))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    let bbox = [
        target.bbox_x as f32,
        target.bbox_y as f32,
        target.bbox_w as f32,
        target.bbox_h as f32,
    ];
    let recognized = tokio::task::spawn_blocking(move || -> AppResult<String> {
        let ocr = resolve_ocr(act_ocr.as_deref())?;
        let crop = crop_region_rgb(&raw, bbox, 6);
        let checked = ocr.recognize_batch_checked(&[crop], &lang_hint)?;
        let first = checked
            .into_iter()
            .next()
            .ok_or_else(|| AppError::Validation("OCR 未返回识别结果".to_string()))?;
        let text = first.map_err(AppError::Validation)?;
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::Validation("OCR 未识别到有效文本，请检查框选范围或手动输入原文".to_string()));
        }
        Ok(trimmed)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    let db_w = db.clone();
    let rid_w = target.id.clone();
    let rid_q = rid_w.clone();
    tokio::task::spawn_blocking(move || -> AppResult<RegionItem> {
        let now = Utc::now().to_rfc3339();
        db_w.write(move |conn| {
            let page_locked: i64 = conn.query_row(
                "SELECT p.page_locked FROM pages p JOIN regions r ON r.page_id = p.id WHERE r.id = ?1",
                params![rid_w],
                |r| r.get(0),
            )?;
            if page_locked != 0 {
                return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
            }
            let affected = conn.execute(
                "UPDATE regions
                 SET source_text = ?1,
                     style_json = json_remove(CASE WHEN json_valid(style_json) THEN style_json ELSE '{}' END, '$.ocr_failed', '$.review_status', '$.review_hash'),
                     updated_at = ?2
                 WHERE id = ?3 AND region_locked = 0",
                params![recognized, now, rid_w],
            )?;
            if affected == 0 {
                return Err(AppError::Validation("该气泡已锁定或不存在，无法写入识别结果".to_string()));
            }
            Ok(())
        })?;
        get_region(&db_w, &rid_q)?.ok_or_else(|| AppError::NotFound("更新后气泡不存在".to_string()))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

/// 单框 OCR：按归一化 bbox 裁切原图，调用当前激活 OcrEngine 识别并写回 `regions.source_text`
pub async fn ocr_single_region(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    region_id: &str,
) -> AppResult<RegionItem> {
    let hub_cl = hub.clone();
    let reg_cl = registry.to_vec();
    let res = ocr_single_region_with(db, region_id, move |act_ocr| {
        hub_cl.get_ocr_with_pref(&reg_cl, act_ocr)
    })
    .await?;
    hub.touch_activity();
    Ok(res)
}
