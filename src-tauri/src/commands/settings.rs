use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::ai::ort_util::probe_runtime_cuda_status;
use crate::ai::registry::{scan_models_dir, ModelPluginInfo};
use crate::db::backup;
use crate::db::models::{
    AppInfo, BackupEntry, FontItem, PromptTemplateItem, ProviderConfig, RestoreBackupResult,
    SaveProviderInput,
};
use crate::db::{repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::media::{fonts, reveal};
use crate::security::credentials;
use crate::state::AppState;

#[derive(Debug, Serialize, Deserialize)]
struct StoredProvider {
    provider_id: String,
    name: String,
    base_url: String,
    model: String,
    #[serde(default)]
    vlm_enabled: bool,
}

pub(crate) fn validate_setting_key(key: &str) -> AppResult<()> {
    const ALLOWED: [&str; 7] = [
        "inpaint.strategy",
        "default.sfx_policy",
        "translation.active_provider_id",
        "translation.timeout_secs",
        "model.active.detector",
        "model.active.ocr",
        "model.active.inpaint",
    ];
    if !ALLOWED.contains(&key) {
        return Err(AppError::Validation(format!("不允许写入的设置键: {key}")));
    }
    Ok(())
}

pub(crate) fn validate_provider_input(input: &SaveProviderInput) -> AppResult<()> {
    let pid = input.provider_id.trim();
    if pid.is_empty()
        || pid.len() > 64
        || !pid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::Validation("provider_id 仅允许 1-64 位字母、数字、-、_".to_string()));
    }
    let url = input.base_url.trim();
    if url.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(AppError::Validation("Base URL 不能为空且必须以 http:// 或 https:// 开头".to_string()));
    }
    if input.name.trim().is_empty() || input.model.trim().is_empty() {
        return Err(AppError::Validation("供应商名称与模型名不能为空".to_string()));
    }
    Ok(())
}

fn read_stored_providers(db: &DbManager) -> AppResult<Vec<StoredProvider>> {
    let settings = repo_settings::get_all_settings(db)?;
    let raw = settings
        .get("translation.providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    Ok(serde_json::from_value(raw).unwrap_or_default())
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppResult<AppInfo> {
    let p = state.db.paths();
    let gpu = probe_runtime_cuda_status();
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_root: p.root.to_string_lossy().to_string(),
        is_portable: p.is_portable,
        models_dir: p.models_dir.to_string_lossy().to_string(),
        fonts_dir: p.fonts_dir.to_string_lossy().to_string(),
        backups_dir: p.backups_dir.to_string_lossy().to_string(),
        cuda_enabled: gpu.compiled,
        cuda_runtime_ready: gpu.ort_ready && gpu.candle_ready,
        cuda_status_message: gpu.message,
        vram_budget_note: "EngineHub 分时互斥零常驻（实测 2.66MP LaMa cuDNN 稳态增量 ~3.5GB / 脉冲 ~4.1GB；RF-DETR 2XL 瞬态峰值上限 7.2GB BFCArena，检测后即释放）".to_string(),
    })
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
pub fn list_fonts(state: State<'_, AppState>) -> AppResult<Vec<FontItem>> {
    fonts::scan_all_fonts(&state.db.paths().fonts_dir)
}

#[tauri::command]
pub fn get_settings_map(state: State<'_, AppState>) -> AppResult<HashMap<String, serde_json::Value>> {
    repo_settings::get_all_settings(&state.db)
}

#[tauri::command]
pub fn set_setting_value(state: State<'_, AppState>, key: String, value: serde_json::Value) -> AppResult<()> {
    validate_setting_key(&key)?;
    repo_settings::set_setting(&state.db, key, value)
}

#[tauri::command]
pub fn list_prompt_templates(state: State<'_, AppState>) -> AppResult<Vec<PromptTemplateItem>> {
    repo_settings::list_prompt_templates(&state.db)
}

#[tauri::command]
pub fn list_providers(state: State<'_, AppState>) -> AppResult<Vec<ProviderConfig>> {
    let stored = read_stored_providers(&state.db)?;
    Ok(stored
        .into_iter()
        .map(|p| {
            let acc = credentials::provider_account(&p.provider_id);
            ProviderConfig {
                provider_id: p.provider_id,
                name: p.name,
                base_url: p.base_url,
                model: p.model,
                vlm_enabled: p.vlm_enabled,
                has_secret: credentials::has_secret(&acc),
            }
        })
        .collect())
}

#[tauri::command]
pub fn save_provider(state: State<'_, AppState>, input: SaveProviderInput) -> AppResult<Vec<ProviderConfig>> {
    validate_provider_input(&input)?;
    let pid = input.provider_id.trim().to_string();
    // 若提交了新 Key 先写入系统凭据管理器，再持久化配置，避免库成功而凭据失败的不一致
    if let Some(ref key) = input.api_key {
        let acc = credentials::provider_account(&pid);
        credentials::set_secret(&acc, key)?;
    }

    let mut stored = read_stored_providers(&state.db)?;
    let entry = StoredProvider {
        provider_id: pid.clone(),
        name: input.name.trim().to_string(),
        base_url: input.base_url.trim().to_string(),
        model: input.model.trim().to_string(),
        vlm_enabled: input.vlm_enabled,
    };
    if let Some(existing) = stored.iter_mut().find(|p| p.provider_id == pid) {
        *existing = entry;
    } else {
        stored.push(entry);
    }
    repo_settings::set_setting(&state.db, "translation.providers".to_string(), serde_json::to_value(&stored)?)?;
    list_providers(state)
}

#[tauri::command]
pub fn delete_provider(state: State<'_, AppState>, provider_id: String) -> AppResult<Vec<ProviderConfig>> {
    let stored = read_stored_providers(&state.db)?;
    let next: Vec<_> = stored.into_iter().filter(|p| p.provider_id != provider_id).collect();
    repo_settings::set_setting(&state.db, "translation.providers".to_string(), serde_json::to_value(&next)?)?;
    let acc = credentials::provider_account(&provider_id);
    let _ = credentials::delete_secret(&acc);
    list_providers(state)
}

#[tauri::command]
pub fn delete_provider_secret(provider_id: String) -> AppResult<()> {
    let acc = credentials::provider_account(&provider_id);
    credentials::delete_secret(&acc)
}

#[tauri::command]
pub async fn create_backup(state: State<'_, AppState>, include_clean_cache: bool) -> AppResult<BackupEntry> {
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
pub async fn restore_backup(state: State<'_, AppState>, filename: String) -> AppResult<RestoreBackupResult> {
    let _guard = state
        .pipeline_lock
        .try_lock()
        .map_err(|_| AppError::Validation("流水线正在运行中，请先取消后再恢复备份".to_string()))?;
    let db = state.db.clone();
    let res = tauri::async_runtime::spawn_blocking(move || backup::restore_backup(&db, &filename))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    state.engine_hub.release_vram();
    Ok(res)
}

#[tauri::command]
pub fn delete_backup(state: State<'_, AppState>, filename: String) -> AppResult<()> {
    backup::delete_backup(state.db.paths(), &filename)
}

#[tauri::command]
pub fn open_app_subdir(state: State<'_, AppState>, kind: String) -> AppResult<()> {
    let paths = state.db.paths();
    let target = match kind.as_str() {
        "root" => &paths.root,
        "models" => &paths.models_dir,
        "fonts" => &paths.fonts_dir,
        "backups" => &paths.backups_dir,
        _ => return Err(AppError::Validation("未知目录类型".to_string())),
    };
    reveal::reveal_path(target)
}
