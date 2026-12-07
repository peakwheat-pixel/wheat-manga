use std::path::PathBuf;

use tauri::ipc::InvokeBody;
use tauri::State;

use crate::ai::registry::scan_models_dir;
use crate::db::repo_settings;
use crate::error::{AppError, AppResult};
use crate::export::quick_file::{
    percent_decode_header_path, read_import_text_file as read_text_file_safe, write_safe_file_bytes,
    MAX_QUICK_EXPORT_BYTES, MAX_TEXT_EXCHANGE_BYTES,
};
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
    state.export_manager.begin_with_lease(&state.db, input, state.acquire_export()?)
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

    let session = state.export_manager.get_session_entry(&session_id)?;
    let manager = state.export_manager.clone();
    let hub = state.engine_hub.clone();
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _session = session;
        let upscaler = if use_upscale {
            Some(hub.get_upscaler_with_pref(&registry, active_upscale.as_deref())?)
        } else {
            None
        };
        let res = manager.append_page(&db, &session_id, page_index, page_id, width, height, bytes, upscaler);
        if use_upscale {
            hub.touch_activity();
        }
        res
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
    state: State<'_, AppState>,
    model_id: String,
    api_key: String,
    task: Option<String>,
) -> AppResult<()> {
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    let task = scoped_task.ok_or_else(|| AppError::Validation("请选择插件任务".into()))?;
    let registry = state.model_registry.read().map_err(|_| AppError::Channel("模型注册表锁异常".into()))?;
    let mut matches = registry.iter().filter(|m| m.id == id && m.task == task && m.backend == "http_plugin");
    let endpoint = matches.next().and_then(|m| m.defaults.as_ref()?.get("endpoint")?.as_str())
        .ok_or_else(|| AppError::Validation("未找到 HTTP 插件端点，请重新扫描".into()))?;
    if matches.next().is_some() { return Err(AppError::Validation("插件 ID 重复".into())); }
    crate::security::endpoint::save(&credentials::http_plugin_account_scoped(&task, &id), endpoint, false, Some(&api_key))
}

#[tauri::command]
pub fn delete_http_plugin_secret(model_id: String, task: Option<String>) -> AppResult<()> {
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    if let Some(t) = scoped_task {
        credentials::delete_secret(&credentials::http_plugin_account_scoped(&t, &id))?;
    }
    credentials::delete_secret(&credentials::http_plugin_account(&id))
}

/// 单页快捷 PNG 导出：仅允许原始二进制 IPC + URI 编码输出路径，复用 export_fs 来源防覆盖校验
#[tauri::command]
pub async fn write_exported_file_bytes(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<usize> {
    let raw_path = read_header(&request, "x-output-path")?;
    let output_path = PathBuf::from(percent_decode_header_path(&raw_path)?);
    let bytes = match request.body() {
        InvokeBody::Raw(raw) => raw.clone(),
        InvokeBody::Json(_) => {
            return Err(AppError::Validation("单页导出仅允许原始二进制 IPC，禁止 JSON/Base64 传输".to_string()));
        }
    };
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        write_safe_file_bytes(&db, &output_path, &bytes, MAX_QUICK_EXPORT_BYTES)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn write_exported_text_file(
    state: State<'_, AppState>,
    output_path: String,
    content: String,
) -> AppResult<usize> {
    let db = state.db.clone();
    let dest = PathBuf::from(output_path);
    tauri::async_runtime::spawn_blocking(move || {
        write_safe_file_bytes(&db, &dest, content.as_bytes(), MAX_TEXT_EXCHANGE_BYTES)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn read_import_text_file(input_path: String) -> AppResult<String> {
    let path = PathBuf::from(input_path);
    tauri::async_runtime::spawn_blocking(move || read_text_file_safe(&path))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}
