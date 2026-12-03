use std::collections::HashMap;

use serde::Deserialize;
use tauri::State;

use crate::ai::registry::{scan_models_dir, ModelPluginInfo};
use crate::db::backup;
use crate::db::models::{
    AppInfo, BackupEntry, FontItem, PromptTemplateItem, ProviderConfig, SaveProviderInput,
};
use crate::db::repo_settings;
use crate::error::{AppError, AppResult};
use crate::media::{fonts, reveal};
use crate::security::credentials;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
struct StoredProvider {
    provider_id: String,
    name: String,
    base_url: String,
    model: String,
    #[serde(default)]
    vlm_enabled: bool,
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> AppResult<AppInfo> {
    let p = state.db.paths();
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_root: p.root.to_string_lossy().to_string(),
        is_portable: p.is_portable,
        models_dir: p.models_dir.to_string_lossy().to_string(),
        fonts_dir: p.fonts_dir.to_string_lossy().to_string(),
        backups_dir: p.backups_dir.to_string_lossy().to_string(),
        cuda_enabled: cfg!(feature = "cuda"),
    })
}

#[tauri::command]
pub fn scan_models(state: State<'_, AppState>) -> AppResult<Vec<ModelPluginInfo>> {
    scan_models_dir(&state.db.paths().models_dir)
}

#[tauri::command]
pub fn list_fonts(state: State<'_, AppState>) -> AppResult<Vec<FontItem>> {
    fonts::scan_custom_fonts(&state.db.paths().fonts_dir)
}

#[tauri::command]
pub fn get_settings_map(
    state: State<'_, AppState>,
) -> AppResult<HashMap<String, serde_json::Value>> {
    repo_settings::get_all_settings(&state.db)
}

#[tauri::command]
pub fn set_setting_value(
    state: State<'_, AppState>,
    key: String,
    value: serde_json::Value,
) -> AppResult<()> {
    repo_settings::set_setting(&state.db, key, value)
}

#[tauri::command]
pub fn list_prompt_templates(state: State<'_, AppState>) -> AppResult<Vec<PromptTemplateItem>> {
    repo_settings::list_prompt_templates(&state.db)
}

#[tauri::command]
pub fn list_providers(state: State<'_, AppState>) -> AppResult<Vec<ProviderConfig>> {
    let settings = repo_settings::get_all_settings(&state.db)?;
    let raw = settings
        .get("translation.providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let stored: Vec<StoredProvider> = serde_json::from_value(raw).unwrap_or_default();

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
pub fn save_provider(
    state: State<'_, AppState>,
    input: SaveProviderInput,
) -> AppResult<Vec<ProviderConfig>> {
    let settings = repo_settings::get_all_settings(&state.db)?;
    let raw = settings
        .get("translation.providers")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let mut stored: Vec<serde_json::Value> = serde_json::from_value(raw).unwrap_or_default();

    let updated_entry = serde_json::json!({
        "provider_id": input.provider_id,
        "name": input.name,
        "base_url": input.base_url,
        "model": input.model,
        "vlm_enabled": input.vlm_enabled,
    });

    let mut replaced = false;
    for item in &mut stored {
        if item.get("provider_id").and_then(|v| v.as_str()) == Some(&input.provider_id) {
            *item = updated_entry.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        stored.push(updated_entry);
    }

    repo_settings::set_setting(
        &state.db,
        "translation.providers".to_string(),
        serde_json::Value::Array(stored),
    )?;

    if let Some(key) = input.api_key {
        let acc = credentials::provider_account(&input.provider_id);
        credentials::set_secret(&acc, &key)?;
    }

    list_providers(state)
}

#[tauri::command]
pub fn delete_provider_secret(provider_id: String) -> AppResult<()> {
    let acc = credentials::provider_account(&provider_id);
    credentials::delete_secret(&acc)
}

#[tauri::command]
pub fn create_backup(
    state: State<'_, AppState>,
    include_clean_cache: bool,
) -> AppResult<BackupEntry> {
    backup::create_backup(&state.db, include_clean_cache, "backup")
}

#[tauri::command]
pub fn list_backups(state: State<'_, AppState>) -> AppResult<Vec<BackupEntry>> {
    backup::list_backups(state.db.paths())
}

#[tauri::command]
pub fn restore_backup(state: State<'_, AppState>, filename: String) -> AppResult<()> {
    backup::restore_backup(&state.db, &filename)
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
