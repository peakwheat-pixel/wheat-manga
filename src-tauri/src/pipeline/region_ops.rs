#[cfg(test)]
use std::collections::HashMap;
use std::sync::Arc;


use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
#[cfg(test)]
use crate::ai::traits::DetectedRegion;
use crate::ai::traits::InpaintStrategy;
use crate::ai::translate::{LlmEndpointConfig};
use crate::db::models::PromptTemplateItem;
#[cfg(test)]
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_regions::{
    get_region, list_page_regions, update_page_clean_path_only, update_page_inpaint_done,
};
use crate::db::{repo_glossary, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint_filtered, PageInpaintJob};

#[cfg(test)]
pub(crate) fn match_rle_to_saved_regions(detected: &[DetectedRegion], saved: &[RegionItem]) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    for r in saved {
        if r.manual_edited || r.inpaint_locked || r.region_locked || r.translation_locked { continue; }
        let bbox = [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32];
        let mut matches = detected.iter().filter(|d| d.bbox == bbox && d.is_sfx == r.is_sfx);
        let Some(first) = matches.next() else { continue };
        if matches.next().is_some() { continue; }
        if let Some(rle) = &first.mask_rle { map.insert(r.id.clone(), rle.clone()); }
    }
    map
}

pub fn resolve_llm_config(db: &DbManager, provider_id: Option<&str>) -> AppResult<LlmEndpointConfig> {
    resolve_endpoint(db, provider_id, false)
}

pub fn resolve_endpoint(db: &DbManager, provider_id: Option<&str>, probe: bool) -> AppResult<LlmEndpointConfig> {
    use crate::ai::translation_mode::{TranslationMode, Capability};
    let settings = repo_settings::get_all_settings(db)?;
    let target_id = provider_id
        .map(str::to_string)
        .or_else(|| settings.get("translation.active_provider_id").and_then(|v| v.as_str()).map(str::to_string))
        .unwrap_or_else(|| "ollama-local".to_string());

    let providers = settings.get("translation.providers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let found = providers
        .into_iter()
        .find(|p| p.get("provider_id").and_then(|v| v.as_str()) == Some(target_id.as_str()))
        .ok_or_else(|| AppError::NotFound(format!("未找到翻译供应商配置: {target_id}")))?;

    let base_url = found.get("base_url").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if base_url.is_empty() {
        return Err(AppError::Validation(format!("供应商 `{target_id}` 的 Base URL 不能为空，请在设置中补全")));
    }
    let timeout_secs = settings
        .get("translation.timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(120)
        .clamp(15, 600);
    let vlm_enabled = found.get("vlm_enabled").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode: TranslationMode = if probe { TranslationMode::Text } else {
        if found["mode"].is_null(){
            TranslationMode::legacy(settings.get("translation.high_quality").and_then(|v| v.as_bool()).unwrap_or(false))
        } else {
            serde_json::from_value(found["mode"].clone()).map_err(|_|AppError::Validation("翻译方式无效，请重新选择并保存".into()))?
        }
    };
    let capability: Capability = serde_json::from_value(found["capability"].clone()).unwrap_or_default();
    mode.validate(capability, vlm_enabled)?;
    let disable_thinking = crate::ai::translate::resolve_disable_thinking(
        found.get("disable_thinking").and_then(|v| v.as_bool()),
        &base_url,
    );
    let api_key = crate::security::endpoint::provider(&target_id, &base_url, mode.vision())?;
    Ok(LlmEndpointConfig {
        base_url,
        model: found.get("model").and_then(|v| v.as_str()).unwrap_or("qwen3.5:9b").to_string(),
        api_key,
        mode, provider_id: Some(target_id),
        disable_thinking,
        timeout_secs,
    })
}

pub fn resolve_active_models(db: &DbManager) -> (Option<String>, Option<String>, Option<String>) {
    let Ok(settings) = repo_settings::get_all_settings(db) else {
        return (None, None, None);
    };
    let get = |k: &str| settings.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
    (get("model.active.detector"), get("model.active.ocr"), get("model.active.inpaint"))
}

pub fn resolve_inpaint_strategy(db: &DbManager) -> AppResult<InpaintStrategy> {
    let settings = repo_settings::get_all_settings(db)?;
    Ok(match settings.get("inpaint.strategy").and_then(|v| v.as_str()).unwrap_or("lama") {
        "auto" => InpaintStrategy::Auto,
        "solid_fill" => InpaintStrategy::SolidFill,
        _ => InpaintStrategy::Lama,
    })
}

pub fn resolve_mask_dilate_offset(db: &DbManager) -> i32 {
    let Ok(settings) = repo_settings::get_all_settings(db) else { return 0; };
    settings
        .get("inpaint.mask_dilate_offset")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(-6, 12) as i32
}

pub fn resolve_detector_conf_threshold(db: &DbManager) -> Option<f32> {
    let Ok(settings) = repo_settings::get_all_settings(db) else { return Some(0.28); };
    let val = settings
        .get("detector.conf_threshold")
        .and_then(|v| v.as_f64())
        .map(|v| (v as f32).clamp(0.15, 0.65))
        .unwrap_or(0.28);
    Some(val)
}

pub fn resolve_template(db: &DbManager, template_id: Option<&str>) -> AppResult<PromptTemplateItem> {
    let list = repo_settings::list_prompt_templates(db)?;
    if let Some(tid) = template_id {
        if let Some(found) = list.iter().find(|t| t.id == tid) {
            return Ok(found.clone());
        }
        return Err(AppError::Validation("所选翻译模板已不存在，请重新选择".into()));
    }
    list.into_iter().next().ok_or_else(|| AppError::NotFound("未找到可用 Prompt 模板".to_string()))
}

/// 单框重擦（engine_mode 默认/lama 显式强制走本地 Candle LaMa，http_plugin 走远端生成式重绘；全库操作移入阻塞池）
pub async fn re_inpaint_single_region(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    region_id: &str,
    engine_mode: Option<&str>,
) -> AppResult<()> {
    let use_http = match engine_mode.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("lama") => false,
        Some("http_plugin") => true,
        Some(other) => return Err(AppError::Validation(format!("不支持的单框擦除模式: {other}"))),
    };

    let rid_owned = region_id.to_string();
    let db_c = db.clone();
    let (target, book_id, existing_clean, partial, all_regions, raw, act_inp, dil_off) =
        tokio::task::spawn_blocking(move || -> AppResult<_> {
            let target = get_region(&db_c, &rid_owned)?
                .ok_or_else(|| AppError::NotFound("未找到目标气泡".to_string()))?;
            if super::retry::flag(&target, "ocr_failed") {
                return Err(AppError::Validation("请先补识别或手动修正原文，再执行单框擦除".into()));
            }
            if target.inpaint_locked {
                return Err(AppError::Validation("该气泡已锁定擦除（inpaint_locked），请先解锁".to_string()));
            }
            let (book_id, existing_clean, page_locked, old_inp_status) = db_c.read(|c| {
                c.query_row(
                    "SELECT book_id, clean_image_path, page_locked, inpaint_status FROM pages WHERE id = ?1",
                    rusqlite::params![target.page_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, String>(3)?)),
                ).map_err(AppError::from)
            })?;
            if page_locked {
                return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
            }
            let all_regions = list_page_regions(&db_c, &target.page_id)?;
            let clean_exists = existing_clean
                .as_deref()
                .and_then(|rel| db_c.paths().resolve_clean_image(rel))
                .is_some_and(|abs| abs.is_file());
            let partial = (all_regions.len() > 1, !clean_exists && old_inp_status == "done");
            let raw = decode_rgb_image(&read_page_raw(&db_c, &target.page_id)?.bytes)?;
            let (_, _, act_inp) = resolve_active_models(&db_c);
            let dil_off = resolve_mask_dilate_offset(&db_c);
            Ok((target, book_id, existing_clean, partial, all_regions, raw, act_inp, dil_off))
        })
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;

    let hub_cl = hub.clone();
    let reg_cl = registry.to_vec();
    let db_cl = db.clone();
    let page_id_cl = target.page_id.clone();
    let rid_run = target.id.clone();
    let rel = tokio::task::spawn_blocking(move || {
        let job = PageInpaintJob {
            book_id: &book_id,
            page_id: &page_id_cl,
            existing_clean_rel: existing_clean.as_deref(),
            raw_rgb: &raw,
            regions: &all_regions,
            rle_map: None,
            sfx_skip: false,
            strategy: InpaintStrategy::Lama,
            mask_dilate_offset: dil_off,
        };
        run_page_inpaint_filtered(&db_cl, &job, Some(&rid_run), None, || {
            if use_http {
                hub_cl.get_http_inpainter(&reg_cl, act_inp.as_deref())
            } else {
                hub_cl.get_local_lama_inpainter(&reg_cl, act_inp.as_deref())
            }
        })
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;
    hub.touch_activity();

    super::retry::set_flags(db, vec![target.id.clone()], &["inpaint_pending"], false).await?;
    let db_w = db.clone();
    let pid_w = target.page_id;
    tokio::task::spawn_blocking(move || {
        if partial == (true, true) {
            crate::db::repo_regions::update_page_inpaint_result(&db_w, pid_w,
                crate::db::repo_regions::BranchState::Failed, Some(rel), Some("擦除失败：原底图缺失，请重试整页擦除".into()))
        } else if partial.0 {
            update_page_clean_path_only(&db_w, pid_w, rel)
        } else {
            update_page_inpaint_done(&db_w, pid_w, rel)
        }
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

pub use crate::pipeline::region_ocr::ocr_single_region;

/// 单框重译（全库读写移入阻塞池，绝不阻塞 Tokio 异步工作线程；原文为空时自动先跑单框 OCR）
pub async fn retranslate_single_region(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    region_id: &str,
    template_id: Option<&str>,
    provider_id: Option<&str>,
) -> AppResult<String> {
    let rid = region_id.to_string();
    let tid = template_id.map(str::to_string);
    let pid_arg = provider_id.map(str::to_string);
    let db_r = db.clone();
    let (mut target, cfg, template, glossary, book_id) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let target = get_region(&db_r, &rid)?
            .ok_or_else(|| AppError::NotFound("未找到目标气泡".to_string()))?;
        if target.translation_locked {
            return Err(AppError::Validation("该气泡已锁定译文（translation_locked），请先解锁".to_string()));
        }
        let (book_id, page_locked): (String, bool) = db_r.read(|c| {
            c.query_row("SELECT book_id, page_locked FROM pages WHERE id = ?1", rusqlite::params![target.page_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
            }).map_err(AppError::from)
        })?;
        if page_locked {
            return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
        }
        let cfg = resolve_llm_config(&db_r, pid_arg.as_deref())?;
        let template = resolve_template(&db_r, tid.as_deref())?;
        let raw_glossary = repo_glossary::list_glossary_terms(&db_r, Some(&book_id))?;
        Ok((target, cfg, template, filter_confirmed_glossary(&raw_glossary), book_id))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;

    if target.source_text.trim().is_empty() {
        target = ocr_single_region(db, hub, registry, &target.id)
            .await
            .map_err(|e| AppError::Validation(format!("当前气泡原文为空且自动单框识别失败：{e}")))?;
        if target.source_text.trim().is_empty() {
            return Err(AppError::Validation("自动单框识别结果仍为空，请先手动填写原文后再重译".to_string()));
        }
    }

    let client = crate::security::endpoint::client_for_url(&cfg.base_url)?;
    use super::translation_job::{self,Job,Action};
    let ctx=translation_job::context(db,&book_id,&target.page_id,Some(&target.id)).await?;
    let image=if cfg.mode.vision(){Some(translation_job::read_image(db,&target.page_id).await?)}else{None};
    let job=Job{db,client:&client,cfg:&cfg,template:&template,glossary:&glossary,image:image.as_ref(),action:Action::Single};
    let index = super::retry::load(db, &target.page_id).await?.iter().position(|r| r.id == target.id)
        .ok_or_else(|| AppError::NotFound("目标气泡已不存在".into()))?;
    let parsed=Box::pin(job.run(&[&target],&[index],&ctx)).await?;
    if !parsed.review_missing.is_empty() {
        return Err(AppError::Validation(format!("校对未完成，已保留初稿。{}",parsed.review_error.unwrap_or_default())));
    }
    let translated = parsed
        .translations
        .get(&target.id)
        .filter(|_| parsed.missing_indices.is_empty())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation("模型未返回该气泡的有效译文，已保留原译文".to_string()))?;

    Ok(translated)
}
