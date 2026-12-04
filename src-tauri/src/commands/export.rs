use tauri::ipc::InvokeBody;
use tauri::State;

use crate::ai::registry::scan_models_dir;
use crate::db::repo_settings;
use crate::error::{AppError, AppResult};
use crate::export::{BeginExportInput, ExportResult, PdfTextRun};
use crate::security::credentials;
use crate::state::AppState;

fn read_header(req: &tauri::ipc::Request<'_>, name: &str) -> AppResult<String> {
    req.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| AppError::Validation(format!("导出请求缺少必要头部: {name}")))
}

#[tauri::command]
pub fn begin_export_session(state: State<'_, AppState>, input: BeginExportInput) -> AppResult<String> {
    state.export_manager.begin_session(&state.db, input)
}

/// 仅接受 Tauri 2 Raw 二进制 IPC 负载，严禁 JSON / Base64 回传成品图
#[tauri::command]
pub async fn append_export_page(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<()> {
    let session_id = read_header(&request, "x-export-session")?;
    let page_index: usize = read_header(&request, "x-page-index")?
        .parse()
        .map_err(|_| AppError::Validation("无效的 x-page-index".to_string()))?;
    let page_id = read_header(&request, "x-page-id")?;
    let width: u32 = read_header(&request, "x-width")?
        .parse()
        .map_err(|_| AppError::Validation("无效的 x-width".to_string()))?;
    let height: u32 = read_header(&request, "x-height")?
        .parse()
        .map_err(|_| AppError::Validation("无效的 x-height".to_string()))?;

    let bytes = match request.body() {
        InvokeBody::Raw(raw) => raw.clone(),
        InvokeBody::Json(_) => {
            return Err(AppError::Validation("导出图像仅允许原始二进制 IPC，禁止 JSON/Base64 传输".to_string()));
        }
    };

    let use_upscale = state.export_manager.is_upscale_enabled(&session_id)?;
    let _pipeline_guard = if use_upscale {
        Some(state.try_acquire_lock("超分导出", "执行超分导出")?)
    } else {
        None
    };

    let registry = if use_upscale {
        let cur = state.model_registry.read().map(|g| g.clone()).unwrap_or_default();
        if cur.is_empty() {
            scan_models_dir(&state.db.paths().models_dir)?
        } else {
            cur
        }
    } else {
        Vec::new()
    };
    let active_upscale = if use_upscale {
        repo_settings::get_all_settings(&state.db)
            .ok()
            .and_then(|m| m.get("model.active.upscale").and_then(|v| v.as_str()).map(str::to_string))
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let manager = state.export_manager.clone();
    let hub = state.engine_hub.clone();
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let upscaler = if use_upscale {
            Some(hub.get_upscaler_with_pref(&registry, active_upscale.as_deref())?)
        } else {
            None
        };
        manager.append_page(&db, &session_id, page_index, page_id, width, height, bytes, upscaler)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn set_export_page_text(
    state: State<'_, AppState>,
    session_id: String,
    page_index: usize,
    page_id: String,
    runs: Vec<PdfTextRun>,
) -> AppResult<()> {
    state
        .export_manager
        .set_page_text(&state.db, &session_id, page_index, page_id, runs)
}

#[tauri::command]
pub async fn finalize_export_session(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<ExportResult> {
    let manager = state.export_manager.clone();
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || manager.finalize_session(&db, &session_id))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub fn cancel_export_session(state: State<'_, AppState>, session_id: String) {
    state.export_manager.cancel_session(&session_id);
}

fn validate_plugin_secret_args(model_id: &str, task: Option<&str>) -> AppResult<(String, Option<String>)> {
    let trimmed_id = model_id.trim();
    if !credentials::is_valid_plugin_id(trimmed_id) {
        return Err(AppError::Validation(
            "模型插件 ID 非法（仅允许 1..64 位 ASCII 字母数字与 - _ .）".to_string(),
        ));
    }
    let scoped_task = match task.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(t) if matches!(t, "inpaint" | "upscale") => Some(t.to_string()),
        Some(other) => return Err(AppError::Validation(format!("不支持凭据作用域的插件任务: {other}"))),
    };
    Ok((trimmed_id.to_string(), scoped_task))
}

#[tauri::command]
pub fn save_http_plugin_secret(
    model_id: String,
    api_key: String,
    task: Option<String>,
) -> AppResult<()> {
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    let account = match scoped_task {
        Some(t) => credentials::http_plugin_account_scoped(&t, &id),
        None => credentials::http_plugin_account(&id),
    };
    credentials::set_secret(&account, &api_key)
}

#[tauri::command]
pub fn delete_http_plugin_secret(model_id: String, task: Option<String>) -> AppResult<()> {
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    if let Some(t) = scoped_task {
        credentials::delete_secret(&credentials::http_plugin_account_scoped(&t, &id))?;
    }
    credentials::delete_secret(&credentials::http_plugin_account(&id))
}
