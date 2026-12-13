use std::collections::HashMap;

use crate::ai::translation_mode::TranslationMode;

use tauri::State;

use crate::ai::translate::resolve_disable_thinking;
use crate::ai::ort_util::probe_runtime_cuda_status;
use crate::ai::provider_probe::{fetch_provider_model_ids, probe_provider_connection};
use crate::ai::registry::scan_models_dir;
use crate::db::backup;
use crate::db::models::{
    AppInfo, BackupEntry, FontItem, PromptTemplateItem, ProviderConfig, RestoreBackupResult,
    SaveProviderInput,
};
use crate::db::{repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::{fonts, reveal};
use crate::security::{credentials, endpoint};
use crate::state::AppState;

#[allow(unused_imports)]
pub(crate) use crate::commands::settings_validation::{
    save_setting_validated, settings_model_supported, validate_provider_input, validate_setting_key,
};

use super::provider_store::{read_stored_providers,StoredProvider};

fn app_info(db: &DbManager) -> AppInfo {
    let p = db.paths();
    let gpu = probe_runtime_cuda_status();
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_root: p.root.to_string_lossy().to_string(),
        is_portable: p.is_portable,
        models_dir: p.models_dir.to_string_lossy().to_string(),
        fonts_dir: p.fonts_dir.to_string_lossy().to_string(),
        backups_dir: p.backups_dir.to_string_lossy().to_string(),
        logs_dir: p.logs_dir.to_string_lossy().to_string(),
        cuda_enabled: gpu.compiled,
        cuda_runtime_ready: gpu.ort_ready && gpu.candle_ready,
        cuda_status_message: gpu.message,
        vram_budget_note: "EngineHub 分时互斥零常驻（16GB 显卡参考：2.66MP LaMa cuDNN 增量约 3.5GB / 峰值约 4.1GB；RF-DETR 2XL 检测瞬态上限 7.2GB，用完即释放）".to_string(),
        // 验收开关：只在数据目录出现该标记文件时为 true，正常使用不会有这个文件
        debug_throw_workbench: p.root.join("nm-v65-throw-workbench.flag").is_file(),
    }
}

#[tauri::command]
pub async fn get_app_info(state: State<'_, AppState>) -> AppResult<AppInfo> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || app_info(&db))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))
}

#[tauri::command]
pub async fn scan_models(state: State<'_, AppState>) -> AppResult<Vec<super::plugin_auth::ScannedModel>> {
    let models_dir = state.db.paths().models_dir.clone();
    let mut models = tauri::async_runtime::spawn_blocking(move || scan_models_dir(&models_dir))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    // 扫描成功不等于当前 EngineHub 有对应加载器。不要让用户保存必然失败的首选项。
    for m in &mut models {
        if m.weights_ready && !settings_model_supported(m) {
            m.weights_ready = false;
            m.error = Some("当前版本不支持此架构、后端或插件地址，请检查 model.json".into());
        }
    }
    *state.model_registry.write().map_err(|_| AppError::Channel("模型注册表锁异常".into()))? = models.clone();
    Ok(models.into_iter().map(super::plugin_auth::scanned).collect())
}

#[tauri::command]
pub async fn list_fonts(state: State<'_, AppState>) -> AppResult<Vec<FontItem>> {
    let fonts_dir = state.db.paths().fonts_dir.clone();
    tauri::async_runtime::spawn_blocking(move || fonts::scan_all_fonts(&fonts_dir))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn get_settings_map(state: State<'_, AppState>) -> AppResult<HashMap<String, serde_json::Value>> {
    let mut settings = repo_settings::get_all_settings(&state.db)?;
    settings.remove("translation.providers");
    crate::desktop::startup::read(&mut settings);
    Ok(settings)
}

#[tauri::command]
pub fn set_setting_value(state: State<'_, AppState>, key: String, value: serde_json::Value) -> AppResult<()> {
    if key == "desktop.autostart" {
        return crate::desktop::startup::set(value.as_bool().ok_or_else(|| AppError::Validation("开机启动需要布尔值".into()))?);
    }
    let _guard = if key.starts_with("translation.") {
        Some(state.try_acquire_lock("保存翻译偏好", "修改翻译偏好")?)
    } else { None };
    if let (Some(task), Some(id)) = (key.strip_prefix("model.active."), value.as_str()) {
        let registry = state.model_registry.read().map_err(|_| AppError::Channel("模型注册表锁异常".into()))?;
        if !id.is_empty() && !registry.iter().any(|m| {
            m.id == id && m.task == task && m.weights_ready && settings_model_supported(m)
        }) {
            return Err(AppError::Validation("模型不可用，请重新扫描并选择".into()));
        }
    }
    save_setting_validated(&state.db, key, value)
}

#[tauri::command]
pub fn list_prompt_templates(state: State<'_, AppState>) -> AppResult<Vec<PromptTemplateItem>> {
    repo_settings::list_prompt_templates(&state.db)
}

pub(crate) fn list_providers_from_db(db: &DbManager) -> AppResult<Vec<ProviderConfig>> {
    let stored = read_stored_providers(db)?;
    let old = TranslationMode::legacy(repo_settings::get_all_settings(db)?.get("translation.high_quality")
        .and_then(|v| v.as_bool()).unwrap_or(false));
    Ok(stored
        .into_iter()
        .map(|p| {
            let url = endpoint::canonical(&p.base_url).unwrap_or_default();
            let auth = endpoint::provider(&p.provider_id, &url, false);
            let allowed = p.vlm_enabled && endpoint::provider(&p.provider_id, &url, true).is_ok();
            let raw_or_url = if url.is_empty() { p.base_url.as_str() } else { url.as_str() };
            let disable_thinking = resolve_disable_thinking(p.disable_thinking, raw_or_url);
            ProviderConfig {
                mode: p.mode.unwrap_or(old), capability: p.capability,
                legacy_images: p.mode.is_none() && p.vlm_enabled,
                local: endpoint::is_loopback_url(&url),
                provider_id: p.provider_id,
                name: p.name,
                base_url: url,
                model: p.model,
                vlm_enabled: allowed,
                disable_thinking,
                has_secret: auth.ok().flatten().is_some(),
                launch_command: p.launch_command,
            }
        })
        .collect())
}

#[tauri::command]
pub fn list_providers(state: State<'_, AppState>) -> AppResult<Vec<ProviderConfig>> {
    list_providers_from_db(&state.db)
}

#[tauri::command]
pub fn save_provider(state: State<'_, AppState>, input: SaveProviderInput) -> AppResult<Vec<ProviderConfig>> {
    validate_provider_input(&input)?;
    let pid = input.provider_id.trim().to_string();
    let _guard = state.try_acquire_lock("保存供应商", "修改供应商")?;
    let mut stored = read_stored_providers(&state.db)?;
    let account = credentials::provider_account(&pid);
    let original = credentials::read_record(&account)?;
    let prev = stored.iter().find(|s| s.provider_id == pid);
    let same = prev.filter(|s| s.model == input.model.trim() && endpoint::canonical(&s.base_url).ok() == endpoint::canonical(&input.base_url).ok());
    let entry = StoredProvider {
        mode: if prev.is_none() { Some(TranslationMode::Text) } else { prev.and_then(|s| s.mode) },
        capability: same.map(|s| s.capability).unwrap_or_default(),
        provider_id: pid.clone(),
        name: input.name.trim().to_string(),
        base_url: endpoint::canonical(&input.base_url)?,
        model: input.model.trim().to_string(),
        vlm_enabled: input.vlm_enabled,
        disable_thinking: Some(input.disable_thinking),
        launch_command: input
            .launch_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };
    if let Some(existing) = stored.iter_mut().find(|p| p.provider_id == pid) {
        *existing = entry;
    } else {
        stored.push(entry);
    }
    let value = serde_json::to_value(&stored)?;
    endpoint::save(&account, &input.base_url, input.vlm_enabled, input.api_key.as_deref())?;
    if let Err(error) = repo_settings::set_setting(&state.db, "translation.providers".to_string(), value) {
        match original {
            Some(record) => credentials::set_secret(&account, &record)?,
            None => credentials::delete_secret(&account)?,
        }
        return Err(error);
    }
    drop(_guard);
    list_providers(state)
}

/// 先删凭据、成功后再删库记录：凭据删除失败时库记录保持不变，避免留下孤儿凭据，
/// 也避免之后用同一 id 重建供应商时静默沿用旧 Key
pub(crate) fn delete_provider_record(
    db: &DbManager,
    provider_id: &str,
    delete_secret: impl FnOnce(&str) -> AppResult<()>,
) -> AppResult<()> {
    let settings = repo_settings::get_all_settings(db)?;
    let active = settings.get("translation.active_provider_id")
        .and_then(|v| v.as_str()).unwrap_or("ollama-local");
    if provider_id == active {
        return Err(AppError::Validation("请先选择其他默认翻译供应商，再删除此项".into()));
    }
    let stored = read_stored_providers(db)?;
    delete_secret(&credentials::provider_account(provider_id))?;
    let next: Vec<_> = stored.into_iter().filter(|p| p.provider_id != provider_id).collect();
    repo_settings::set_setting(db, "translation.providers".to_string(), serde_json::to_value(&next)?)
}

#[tauri::command]
pub fn delete_provider(state: State<'_, AppState>, provider_id: String) -> AppResult<Vec<ProviderConfig>> {
    let _guard = state.try_acquire_lock("删除供应商", "删除供应商")?;
    delete_provider_record(&state.db, &provider_id, credentials::delete_secret)?;
    drop(_guard);
    list_providers(state)
}

#[tauri::command]
pub fn delete_provider_secret(state: State<'_, AppState>, provider_id: String) -> AppResult<()> {
    let _guard = state.try_acquire_lock("清除供应商凭据", "清除供应商凭据")?;
    let acc = credentials::provider_account(&provider_id);
    credentials::delete_secret(&acc)
}

#[tauri::command]
pub async fn test_provider_connection(state: State<'_, AppState>, provider_id: String) -> AppResult<String> {
    let _guard = state.try_acquire_lock("测试连接", "测试连接")?;
    crate::ai::provider_probe::cancellable_probe(&state.pipeline_cancel, probe_provider_connection(&state.db, &provider_id)).await
}

#[tauri::command]
pub async fn fetch_provider_models(state: State<'_, AppState>, provider_id: String) -> AppResult<Vec<String>> {
    let _guard = state.try_acquire_lock("拉取模型", "拉取模型")?;
    crate::ai::provider_probe::cancellable_probe(&state.pipeline_cancel, fetch_provider_model_ids(&state.db, &provider_id)).await
}

#[tauri::command]
pub async fn create_backup(state: State<'_, AppState>, include_clean_cache: bool) -> AppResult<BackupEntry> {
    let _guard = state.try_acquire_lock("创建备份", "备份")?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || backup::create_backup(&db, include_clean_cache, "backup"))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn list_backups(state: State<'_, AppState>) -> AppResult<Vec<BackupEntry>> {
    backup::list_backups(state.db.paths())
}

#[tauri::command]
pub async fn restore_backup(state: State<'_, AppState>, filename: String, trust_sources: Option<String>) -> AppResult<RestoreBackupResult> {
    let _guard = state.try_acquire_lock("备份恢复", "恢复备份")?;
    let db = state.db.clone();
    let res = tauri::async_runtime::spawn_blocking(move || backup::restore_backup_with_trust(&db, &filename, trust_sources))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    state.engine_hub.release_vram();
    Ok(res)
}

#[tauri::command]
pub fn delete_backup(state: State<'_, AppState>, filename: String) -> AppResult<()> {
    backup::delete_backup(&state.db, &filename)
}

#[tauri::command]
pub fn open_app_subdir(state: State<'_, AppState>, kind: String) -> AppResult<()> {
    let paths = state.db.paths();
    let target = match kind.as_str() {
        "root" => &paths.root,
        "models" => &paths.models_dir,
        "fonts" => &paths.fonts_dir,
        "backups" => &paths.backups_dir,
        "logs" => &paths.logs_dir,
        _ => return Err(AppError::Validation("未知目录类型".to_string())),
    };
    reveal::reveal_path(target)
}

#[cfg(test)]
#[test]
fn default_provider_is_protected_before_secret_deletion() {
    let root = crate::tests::TempDirGuard::new("settings-protect-default");
    let paths = crate::db::paths::AppPaths::from_root(root.to_path_buf(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let result = delete_provider_record(&db, "ollama-local", |_| panic!("不得删除默认凭据"));
    assert!(matches!(result, Err(AppError::Validation(_))));
}
