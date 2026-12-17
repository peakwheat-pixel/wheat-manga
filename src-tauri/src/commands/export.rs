use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::ipc::InvokeBody;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

use crate::commands::pipeline::snapshot_registry;
use super::upscale_route;
use crate::db::models_pipeline::RegionItem;
use crate::db::repo_export_queries;
use crate::error::{AppError, AppResult};
use crate::export::quick_file::{
    read_import_text_file as read_text_file_safe, write_safe_file_bytes, MAX_QUICK_EXPORT_BYTES, MAX_TEXT_EXCHANGE_BYTES,
};
use crate::export::{BeginExportInput, ExportResult, InputPixelFormat, PdfTextRun};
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
pub async fn begin_export_session(
    state: State<'_, AppState>, input: BeginExportInput, target_token: String,
) -> AppResult<String> {
    let lease = state.acquire_export()?;
    let (manager, db) = (state.export_manager.clone(), state.db.clone());
    tauri::async_runtime::spawn_blocking(move || manager.begin_with_lease(&db, input, &target_token, lease))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))?
}

/// 仅接受 Tauri 2 Raw 二进制 IPC 负载，严禁 JSON / Base64 回传成品图
#[tauri::command]
pub async fn append_export_page(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<()> {
    let session_id = read_header(&request, "x-export-session")?;
    let page_index: usize = read_header(&request, "x-page-index")?.parse().map_err(|_| AppError::Validation("无效的 x-page-index".into()))?;
    let page_id = read_header(&request, "x-page-id")?;
    let width: u32 = read_header(&request, "x-width")?.parse().map_err(|_| AppError::Validation("无效的 x-width".into()))?;
    let height: u32 = read_header(&request, "x-height")?.parse().map_err(|_| AppError::Validation("无效的 x-height".into()))?;
    let pixel_format = InputPixelFormat::parse_header(request.headers().get("x-pixel-format").and_then(|v| v.to_str().ok()))?;
    let bytes = match request.body() {
        InvokeBody::Raw(raw) => raw.clone(),
        InvokeBody::Json(_) => return Err(AppError::Validation("导出图像仅允许原始二进制 IPC，禁止 JSON/Base64 传输".into())),
    };

    let use_upscale = state.export_manager.is_upscale_enabled(&session_id)?;
    let registry = if use_upscale { snapshot_registry(&state).await? } else { Vec::new() };
    let expected = if use_upscale { Some(read_header(&request, "x-upscale-route")?) } else { None };

    let session = state.export_manager.get_session_entry(&session_id)?;
    let manager = state.export_manager.clone();
    let hub = state.engine_hub.clone();
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _session = session;
        let upscaler = if let Some(expected) = expected {
            let info = upscale_route::resolve(&db, &registry)?;
            upscale_route::verify(info, &expected)?;
            Some(hub.load_upscaler(info)?)
        } else {
            None
        };
        let res = manager.append_page_with_format(
            &db, &session_id, page_index, page_id, width, height, bytes, pixel_format, upscaler,
        );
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
pub async fn list_pages_regions_batch(
    state: State<'_, AppState>,
    page_ids: Vec<String>,
) -> AppResult<HashMap<String, Vec<RegionItem>>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || repo_export_queries::list_pages_regions_batch(&db, &page_ids))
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
    expected_endpoint: String,
    authorize_without_key: bool,
) -> AppResult<()> {
    let _guard = state.try_acquire_lock("保存插件授权", "修改插件授权")?;
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    let task = scoped_task.ok_or_else(|| AppError::Validation("请选择插件任务".into()))?;
    let registry = state.model_registry.read().map_err(|_| AppError::Channel("模型注册表锁异常".into()))?;
    let mut matches = registry.iter().filter(|m| m.id == id && m.task == task && m.backend == "http_plugin");
    let endpoint = matches.next().and_then(|m| m.defaults.as_ref()?.get("endpoint")?.as_str())
        .ok_or_else(|| AppError::Validation("未找到 HTTP 插件端点，请重新扫描".into()))?;
    if matches.next().is_some() { return Err(AppError::Validation("插件 ID 重复".into())); }
    super::plugin_auth::save(&task, &id, endpoint, &expected_endpoint, &api_key, authorize_without_key)
}

#[tauri::command]
pub fn delete_http_plugin_secret(model_id: String, task: Option<String>) -> AppResult<()> {
    let (id, scoped_task) = validate_plugin_secret_args(&model_id, task.as_deref())?;
    if let Some(t) = scoped_task {
        credentials::delete_secret(&credentials::http_plugin_account_scoped(&t, &id))?;
    }
    credentials::delete_secret(&credentials::http_plugin_account(&id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialogSpec {
    pub title: String,
    pub default_file_name: String,
    pub filter_name: String,
    pub filter_exts: Vec<String>,
    #[serde(default)]
    pub image_directory: bool,
    #[serde(default)]
    pub directory_prefix: Option<String>,
}

/// 保存对话框的结果：只交给前端一次性令牌与文件名，路径留在 Rust 侧
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedTarget {
    pub token: String,
    pub file_name: String,
}

/// 打开对话框选中的校对文本；路径不经过前端
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedText {
    pub file_name: String,
    pub content: String,
}

fn file_name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 弹出原生保存对话框，并把所选路径登记为一次性令牌。
/// 阻塞式对话框不能跑在主线程或异步运行时线程上，所以放在 spawn_blocking 里
#[tauri::command]
pub async fn pick_export_target(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    spec: FileDialogSpec,
) -> AppResult<Option<PickedTarget>> {
    let app_state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let exts: Vec<&str> = spec.filter_exts.iter().map(String::as_str).collect();
        let dialog = window.dialog().file().set_parent(&window).set_title(&spec.title);
        let picked = if spec.image_directory {
            dialog.blocking_pick_folder()
        } else {
            dialog.set_file_name(&spec.default_file_name).add_filter(&spec.filter_name, &exts).blocking_save_file()
        }.and_then(|picked| picked.into_path().ok());
        let Some(path) = picked else { return Ok(None) };
        let grants = app_state.export_manager.path_grants();
        if spec.image_directory {
            let prefix = spec.directory_prefix.as_deref().unwrap_or("图片");
            let target = crate::export::types::ExportTarget::capture_output_directory(path, prefix, &spec.default_file_name)?;
            let file_name = file_name_of(target.path());
            return Ok(Some(PickedTarget { token: grants.issue_target(target, Instant::now())?, file_name }));
        }
        let file_name = file_name_of(&path);
        let token = grants.issue_write(path, Instant::now())?;
        Ok(Some(PickedTarget { token, file_name }))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

/// 弹出原生打开对话框并直接读入校对文本，路径不经过前端
#[tauri::command]
pub async fn pick_import_text_file(window: tauri::WebviewWindow, spec: FileDialogSpec) -> AppResult<Option<ImportedText>> {
    tauri::async_runtime::spawn_blocking(move || {
        let exts: Vec<&str> = spec.filter_exts.iter().map(String::as_str).collect();
        let Some(path) = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(&spec.title)
            .add_filter(&spec.filter_name, &exts)
            .blocking_pick_file()
            .and_then(|picked| picked.into_path().ok())
        else {
            return Ok(None);
        };
        let content = read_text_file_safe(&path)?;
        let file_name = file_name_of(&path);
        Ok(Some(ImportedText { file_name, content }))
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

/// 单页快捷 PNG 导出：仅允许原始二进制 IPC。目标路径由 Rust 侧的保存对话框选定，
/// 这里只认一次性令牌，前端不再能指定任意写入路径
#[tauri::command]
pub async fn write_exported_file_bytes(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> AppResult<usize> {
    let token = read_header(&request, "x-export-token")?;
    let target = state.export_manager.path_grants().take_write(&token, Instant::now())?;
    let bytes = match request.body() {
        InvokeBody::Raw(raw) => raw.clone(),
        InvokeBody::Json(_) => {
            return Err(AppError::Validation("单页导出仅允许原始二进制 IPC，禁止 JSON/Base64 传输".to_string()));
        }
    };
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        write_safe_file_bytes(&db, &target, &bytes, MAX_QUICK_EXPORT_BYTES)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn write_exported_text_file(
    state: State<'_, AppState>,
    token: String,
    content: String,
) -> AppResult<usize> {
    let target = state.export_manager.path_grants().take_write(&token, Instant::now())?;
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        write_safe_file_bytes(&db, &target, content.as_bytes(), MAX_TEXT_EXCHANGE_BYTES)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}
