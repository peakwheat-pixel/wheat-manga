//! 预览与逐页导出共用同一个选择器。所选模型或端点变化时禁止静默改用其他服务。
use crate::ai::engine_hub::select_ready_plugin;
use crate::ai::registry::ModelPluginInfo;
use crate::db::{repo_settings, DbManager};
use crate::error::{AppError, AppResult};
use crate::security::endpoint;
use crate::state::AppState;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;

#[derive(Serialize)]
pub struct UpscaleRoute {
    id: String,
    origin: Option<String>,
    fingerprint: String,
}

fn select<'a>(registry: &'a [ModelPluginInfo], preferred: Option<&str>) -> AppResult<&'a ModelPluginInfo> {
    select_ready_plugin(registry, "upscale", preferred, "超分", |m| match m.backend.as_str() {
        "ort" => Some(0),
        "http_plugin" => Some(1),
        _ => None,
    })
}

pub(super) fn resolve<'a>(db: &DbManager, registry: &'a [ModelPluginInfo]) -> AppResult<&'a ModelPluginInfo> {
    let settings = repo_settings::get_all_settings(db)?;
    let preferred = settings.get("model.active.upscale").and_then(|v| v.as_str());
    select(registry, preferred)
}

fn describe(info: &ModelPluginInfo) -> AppResult<UpscaleRoute> {
    let url = if info.backend == "http_plugin" {
        let raw = info.defaults.as_ref().and_then(|v| v.get("endpoint")?.as_str()).unwrap_or("");
        Some(endpoint::canonical(raw)?)
    } else { None };
    let origin = url.as_ref().map(|u| reqwest::Url::parse(u)
        .map(|v| v.origin().ascii_serialization())
        .map_err(|_| AppError::Validation("超分服务地址无效".into()))).transpose()?;
    let identity = serde_json::to_vec(&(&info.id, &info.backend, &info.arch, url))?;
    Ok(UpscaleRoute { id: info.id.clone(), origin, fingerprint: format!("{:x}", Sha256::digest(identity)) })
}

pub(super) fn verify(info: &ModelPluginInfo, expected: &str) -> AppResult<()> {
    if describe(info)?.fingerprint != expected {
        return Err(AppError::Validation("超分模型或服务地址已变化，请重新打开导出窗口并核对".into()));
    }
    Ok(())
}

#[tauri::command]
pub async fn preview_upscaler(state: State<'_, AppState>) -> AppResult<UpscaleRoute> {
    let registry = super::registry_snapshot::snapshot_registry(&state).await?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let info = resolve(&db, &registry)?;
        let route = describe(info)?;
        if route.origin.is_some() && !super::plugin_auth::authorized(info) {
            return Err(AppError::Validation(format!("请先在设置 → 模型管理中授权超分插件 {}", info.id)));
        }
        Ok(route)
    }).await.map_err(|e| AppError::Channel(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, backend: &str, endpoint: &str) -> ModelPluginInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "name":id, "task":"upscale", "backend":backend, "arch":"test",
            "languages":[], "dir_path":"test", "weights_ready":true, "total_bytes":1,
            "defaults":{"endpoint":endpoint}
        })).unwrap()
    }

    #[test]
    fn explicit_http_overrides_local_and_changed_routes_are_rejected() {
        let local = model("local", "ort", "");
        let a = model("a", "http_plugin", "https://a.example.invalid/v1");
        let z = model("z", "http_plugin", "https://z.example.invalid/v1");
        let all = [a.clone(), z.clone(), local];
        assert!(describe(select(&all, None).unwrap()).unwrap().origin.is_none());
        let chosen = select(&all, Some("a")).unwrap();
        let preview = describe(chosen).unwrap();
        assert_eq!(preview.origin.as_deref(), Some("https://a.example.invalid"));
        assert_eq!(select(&all[..2], None).unwrap().id, "z");
        assert!(select(&all, Some("missing")).is_err());
        assert!(verify(chosen, &preview.fingerprint).is_ok());
        assert!(verify(&z, &preview.fingerprint).is_err());
        let other_path = model("a", "http_plugin", "https://a.example.invalid/v2");
        assert!(verify(&other_path, &preview.fingerprint).is_err());
    }
}
