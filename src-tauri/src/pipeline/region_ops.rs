use std::collections::HashMap;
use std::sync::Arc;

use reqwest::Client;

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{DetectedRegion, InpaintStrategy};
use crate::ai::translate::{translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput};
use crate::db::models::PromptTemplateItem;
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_regions::{
    get_region, list_page_regions, update_page_clean_path_only, update_page_inpaint_done,
    update_region_translation,
};
use crate::db::{repo_glossary, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::mask_utils::{decode_rgb_image, run_page_inpaint, PageInpaintJob};
use crate::security::credentials;

pub(crate) fn match_rle_to_saved_regions(
    detected: &[DetectedRegion],
    saved: &[RegionItem],
) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    for r in saved {
        let mut best: Option<(f64, &Vec<u8>)> = None;
        for d in detected {
            let Some(ref rle) = d.mask_rle else { continue };
            let dx = (d.bbox[0] as f64 - r.bbox_x).abs() + (d.bbox[1] as f64 - r.bbox_y).abs();
            if dx < 0.015 && best.is_none_or(|(b, _)| dx < b) {
                best = Some((dx, rle));
            }
        }
        if let Some((_, rle)) = best {
            map.insert(r.id.clone(), rle.clone());
        }
    }
    map
}

pub fn resolve_llm_config(db: &DbManager, provider_id: Option<&str>) -> AppResult<LlmEndpointConfig> {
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
    let acc = credentials::provider_account(&target_id);
    Ok(LlmEndpointConfig {
        base_url,
        model: found.get("model").and_then(|v| v.as_str()).unwrap_or("qwen3.5:9b").to_string(),
        api_key: credentials::get_secret(&acc),
        vlm_enabled: found.get("vlm_enabled").and_then(|v| v.as_bool()).unwrap_or(false),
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

pub fn resolve_template(db: &DbManager, template_id: Option<&str>) -> AppResult<PromptTemplateItem> {
    let list = repo_settings::list_prompt_templates(db)?;
    if let Some(tid) = template_id {
        if let Some(found) = list.iter().find(|t| t.id == tid) {
            return Ok(found.clone());
        }
    }
    list.into_iter().next().ok_or_else(|| AppError::NotFound("未找到可用 Prompt 模板".to_string()))
}

/// 单框强制 LaMa 重擦（校验 page_locked 与 inpaint_locked，首擦前不误标整页 done）
pub async fn re_inpaint_single_region(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    registry: &[ModelPluginInfo],
    region_id: &str,
) -> AppResult<()> {
    let target = get_region(db, region_id)?.ok_or_else(|| AppError::NotFound("未找到目标气泡".to_string()))?;
    if target.inpaint_locked {
        return Err(AppError::Validation("该气泡已锁定擦除（inpaint_locked），请先解锁".to_string()));
    }
    let (book_id, existing_clean, page_locked, old_inp_status) = db.read(|c| {
        c.query_row(
            "SELECT book_id, clean_image_path, page_locked, inpaint_status FROM pages WHERE id = ?1",
            rusqlite::params![target.page_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)? != 0, r.get::<_, String>(3)?)),
        ).map_err(AppError::from)
    })?;
    if page_locked {
        return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
    }

    let all_regions = list_page_regions(db, &target.page_id)?;
    let clean_exists = existing_clean
        .as_deref()
        .and_then(|rel| db.paths().resolve_clean_image(rel))
        .is_some_and(|abs| abs.is_file());
    let has_other_unpainted = !clean_exists && all_regions.len() > 1 && old_inp_status != "done";
    let synthetic_regions: Vec<_> = all_regions.into_iter().map(|mut r| {
        if r.id != region_id { r.inpaint_locked = true; }
        r
    }).collect();

    let raw = decode_rgb_image(&read_page_raw(db, &target.page_id)?.bytes)?;
    let (_, _, act_inp) = resolve_active_models(db);
    let hub_cl = hub.clone();
    let reg_cl = registry.to_vec();
    let db_cl = db.clone();
    let page_id_cl = target.page_id.clone();

    let rel = tokio::task::spawn_blocking(move || {
        let job = PageInpaintJob {
            book_id: &book_id,
            page_id: &page_id_cl,
            existing_clean_rel: existing_clean.as_deref(),
            raw_rgb: &raw,
            regions: &synthetic_regions,
            rle_map: None,
            sfx_skip: false,
            strategy: InpaintStrategy::Lama,
        };
        run_page_inpaint(&db_cl, &job, || hub_cl.get_inpainter_with_pref(&reg_cl, act_inp.as_deref()))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))??;
    hub.touch_activity();
    if has_other_unpainted {
        update_page_clean_path_only(db, target.page_id, rel)
    } else {
        update_page_inpaint_done(db, target.page_id, rel)
    }
}

/// 单框重译（校验 page_locked 与 translation_locked，force=true 允许覆写 manual_edited）
pub async fn retranslate_single_region(
    db: &Arc<DbManager>,
    region_id: &str,
    template_id: Option<&str>,
    provider_id: Option<&str>,
) -> AppResult<String> {
    let target = get_region(db, region_id)?.ok_or_else(|| AppError::NotFound("未找到目标气泡".to_string()))?;
    if target.translation_locked {
        return Err(AppError::Validation("该气泡已锁定译文（translation_locked），请先解锁".to_string()));
    }
    let (book_id, page_locked): (String, bool) = db.read(|c| {
        c.query_row("SELECT book_id, page_locked FROM pages WHERE id = ?1", rusqlite::params![target.page_id], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
        }).map_err(AppError::from)
    })?;
    if page_locked {
        return Err(AppError::Validation("该页已整页锁定（page_locked），请先解锁".to_string()));
    }
    let cfg = resolve_llm_config(db, provider_id)?;
    let template = resolve_template(db, template_id)?;
    let raw_glossary = repo_glossary::list_glossary_terms(db, Some(&book_id))?;
    let glossary = filter_confirmed_glossary(&raw_glossary);
    let client = Client::new();
    let input = vec![TranslateBubbleInput { id: target.id.clone(), index: 0, source_text: target.source_text.clone() }];
    let parsed = translate_page_bubbles(&client, &cfg, &template, &glossary, &[], &input, None).await?;
    let translated = parsed
        .translations
        .get(&target.id)
        .filter(|_| parsed.missing_indices.is_empty())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation("模型未返回该气泡的有效译文，已保留原译文".to_string()))?;
    update_region_translation(db, target.id, translated.clone(), true)?;
    Ok(translated)
}
