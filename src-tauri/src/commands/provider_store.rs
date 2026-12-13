use super::settings::list_providers_from_db;
use crate::ai::translation_mode::{Capability, TranslationMode};
use crate::db::{models::ProviderConfig, repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::security::endpoint;
use serde::{Deserialize, Serialize};
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct StoredProvider {
    #[serde(default)]
    pub(super) mode: Option<TranslationMode>,
    #[serde(default)]
    pub(super) capability: Capability,
    pub(super) provider_id: String,
    pub(super) name: String,
    pub(super) base_url: String,
    pub(super) model: String,
    #[serde(default)]
    pub(super) vlm_enabled: bool,
    #[serde(default)]
    pub(super) disable_thinking: Option<bool>,
    /// 本机服务未监听时执行的启动命令；空表示不自动拉起。只有回环地址才会被执行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) launch_command: Option<String>,
}

pub(super) fn read_stored_providers(db: &DbManager) -> AppResult<Vec<StoredProvider>> {
    let settings = repo_settings::get_all_settings(db)?;
    let raw = settings
        .get("translation.providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let mut raw = raw;
    for item in raw.as_array_mut().into_iter().flatten() {
        if serde_json::from_value::<Capability>(item["capability"].clone()).is_err() && item.is_object() {
            item["capability"] = serde_json::json!("unknown");
        }
        if serde_json::from_value::<TranslationMode>(item["mode"].clone()).is_err() && item.is_object() {
            item["mode"] = serde_json::Value::Null;
        }
    }
    Ok(serde_json::from_value(raw)?)
}

pub(crate) fn update_preference(
    db: &DbManager,
    id: &str,
    url: &str,
    model: &str,
    mode: Option<TranslationMode>,
    capability: Option<Capability>,
) -> AppResult<Vec<ProviderConfig>> {
    let mut stored = read_stored_providers(db)?;
    let p = stored
        .iter_mut()
        .find(|p| {
            p.provider_id == id && p.model == model && endpoint::canonical(&p.base_url).as_deref().ok() == Some(url)
        })
        .ok_or_else(|| AppError::Validation("供应商已变化，请刷新后重试".into()))?;
    if let Some(cap) = capability {
        p.capability = cap;
    }
    if let Some(m) = mode {
        m.validate(p.capability, p.vlm_enabled)?;
        if m.vision() {
            endpoint::provider(id, url, true)?;
        }
        p.mode = Some(m);
    }
    repo_settings::set_setting(db, "translation.providers".into(), serde_json::to_value(stored)?)?;
    list_providers_from_db(db)
}

#[derive(Deserialize)]
pub struct ExpectedProvider {
    provider_id: String,
    base_url: String,
    model: String,
    mode: TranslationMode,
    vlm_enabled: bool,
}

pub fn verify_selection(db: &DbManager, id: Option<&str>, expected: Option<ExpectedProvider>) -> AppResult<()> {
    let changed = || AppError::Validation("翻译设置与工作台不一致，请重新进入工作台并确认模型和方式".into());
    let p = expected.ok_or_else(changed)?;
    if id != Some(&p.provider_id) || (p.mode.vision() && !p.vlm_enabled) {
        return Err(changed());
    }
    let current = crate::pipeline::region_ops::resolve_llm_config(db, id)?;
    if current.mode != p.mode
        || current.model != p.model
        || endpoint::canonical(&current.base_url)? != endpoint::canonical(&p.base_url)?
    {
        return Err(changed());
    }
    Ok(())
}

/// 所有可重试页只欠擦除时，不应因翻译服务禁用、授权撤销等原因阻断修图。
pub fn retry_inpaint_only(db: &DbManager, book: &str) -> AppResult<bool> {
    let pages = crate::db::repo_books::list_pages(db, book)?;
    let (targets, _) = crate::pipeline::orchestrator::select_target_pages(&pages, None, true, None, None);
    for page in targets.iter().filter(|p| !p.page_locked) {
        if !matches!(page.translate_status.as_str(), "done" | "skipped")
            || matches!(page.error_stage.as_deref(), Some("detect" | "ocr"))
            || page.error_message.as_deref().is_some_and(|s| s.contains("漏翻"))
            || crate::db::repo_regions::list_page_regions(db, &page.id)?
                .iter()
                .any(|r| {
                    crate::pipeline::translation_job::pending(r)
                        || crate::pipeline::retry::flag(r, "translation_pending")
                        || crate::pipeline::retry::flag(r, "ocr_failed")
                })
        {
            return Ok(false);
        }
    }
    Ok(true)
}
