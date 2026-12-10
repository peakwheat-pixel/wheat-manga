use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::ai::translate::resolve_disable_thinking;
use crate::ai::ort_util::probe_runtime_cuda_status;
use crate::ai::provider_probe::{fetch_provider_model_ids, probe_provider_connection};
use crate::ai::registry::{scan_models_dir, ModelPluginInfo};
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
    save_setting_validated, validate_provider_input, validate_setting_key,
};

#[derive(Debug, Serialize, Deserialize)]
struct StoredProvider {
    provider_id: String,
    name: String,
    base_url: String,
    model: String,
    #[serde(default)]
    vlm_enabled: bool,
    #[serde(default)]
    disable_thinking: Option<bool>,
    /// 本机服务未监听时执行的启动命令；空表示不自动拉起。只有回环地址才会被执行
    #[serde(default, skip_serializing_if = "Option::is_none")]
    launch_command: Option<String>,
}

fn read_stored_providers(db: &DbManager) -> AppResult<Vec<StoredProvider>> {
    let settings = repo_settings::get_all_settings(db)?;
    let raw = settings
        .get("translation.providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    Ok(serde_json::from_value(raw).unwrap_or_default())
}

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
pub async fn scan_models(state: State<'_, AppState>) -> AppResult<Vec<ModelPluginInfo>> {
    let models_dir = state.db.paths().models_dir.clone();
    let models = tauri::async_runtime::spawn_blocking(move || scan_models_dir(&models_dir))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    if let Ok(mut guard) = state.model_registry.write() {
        *guard = models.clone();
    }
    Ok(models)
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
    Ok(settings)
}

#[tauri::command]
pub fn set_setting_value(state: State<'_, AppState>, key: String, value: serde_json::Value) -> AppResult<()> {
    save_setting_validated(&state.db, key, value)
}

#[tauri::command]
pub fn list_prompt_templates(state: State<'_, AppState>) -> AppResult<Vec<PromptTemplateItem>> {
    repo_settings::list_prompt_templates(&state.db)
}

pub(crate) fn list_providers_from_db(db: &DbManager) -> AppResult<Vec<ProviderConfig>> {
    let stored = read_stored_providers(db)?;
    Ok(stored
        .into_iter()
        .map(|p| {
            let url = endpoint::canonical(&p.base_url).unwrap_or_default();
            let auth = endpoint::provider(&p.provider_id, &url, p.vlm_enabled);
            let raw_or_url = if url.is_empty() { p.base_url.as_str() } else { url.as_str() };
            let disable_thinking = resolve_disable_thinking(p.disable_thinking, raw_or_url);
            ProviderConfig {
                provider_id: p.provider_id,
                name: p.name,
                base_url: url,
                model: p.model,
                vlm_enabled: p.vlm_enabled && auth.is_ok(),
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
    endpoint::save(&credentials::provider_account(&pid), &input.base_url, input.vlm_enabled, input.api_key.as_deref())?;
    let mut stored = read_stored_providers(&state.db)?;
    let entry = StoredProvider {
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
    repo_settings::set_setting(&state.db, "translation.providers".to_string(), serde_json::to_value(&stored)?)?;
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
    delete_secret(&credentials::provider_account(provider_id))?;
    let stored = read_stored_providers(db)?;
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
pub fn delete_provider_secret(provider_id: String) -> AppResult<()> {
    let acc = credentials::provider_account(&provider_id);
    credentials::delete_secret(&acc)
}

#[tauri::command]
pub async fn test_provider_connection(state: State<'_, AppState>, provider_id: String) -> AppResult<String> {
    probe_provider_connection(&state.db, &provider_id).await
}

#[tauri::command]
pub async fn fetch_provider_models(state: State<'_, AppState>, provider_id: String) -> AppResult<Vec<String>> {
    fetch_provider_model_ids(&state.db, &provider_id).await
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
