use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
#[path = "registry_hash.rs"]
mod registry_hash;
use registry_hash::verify_file_sha256;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};


use crate::error::AppResult;
use crate::security::credentials;

const MODEL_TASKS: [&str; 4] = ["detector", "ocr", "inpaint", "upscale"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFileManifest {
    pub role: String,
    pub path: String,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub id: String,
    pub name: String,
    pub task: String,
    pub backend: String,
    pub arch: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub files: Vec<ModelFileManifest>,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub defaults: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelPluginInfo {
    pub id: String,
    pub name: String,
    pub task: String,
    pub backend: String,
    pub arch: String,
    pub languages: Vec<String>,
    pub dir_path: String,
    pub weights_ready: bool,
    pub sha256_verified: Option<bool>,
    pub total_bytes: u64,
    #[serde(default)]
    pub files: Vec<ModelFileManifest>,
    pub input: Option<serde_json::Value>,
    pub defaults: Option<serde_json::Value>,
    #[serde(default)]
    pub has_secret: Option<bool>,
    pub error: Option<String>,
}

fn is_safe_rel_model_path(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty() && !p.is_absolute() && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// 凭据探测：http_plugin 插件 `task` / `model_id` 在服务地址 `url` 上是否已存有凭据。生产环境查系统凭据管理器，测试注入自己的实现
pub type SecretProbe<'a> = &'a dyn Fn(&str, &str, &str) -> bool;

/// 扫描外置 models/{detector,ocr,inpaint,upscale}/<model-id>/model.json 并校验权重与 SHA-256（带 (mtime, size) 缓存）；
/// 遇到 http_plugin 插件会读一次系统凭据管理器，判断是否已存凭据
pub fn scan_models_dir(models_dir: &Path) -> AppResult<Vec<ModelPluginInfo>> {
    scan_models_dir_with(models_dir, Some(&|task, id, url| {
        crate::security::endpoint::plugin(&credentials::http_plugin_account_scoped(task, id), url).ok().flatten().is_some()
    }))
}

/// 同 `scan_models_dir`。`probe` 传 `None` 时不探测凭据（`has_secret` 一律为空），用于不该读凭据管理器的场合
pub fn scan_models_dir_with(models_dir: &Path, probe: Option<SecretProbe>) -> AppResult<Vec<ModelPluginInfo>> {
    let mut plugins = Vec::new();
    for task in MODEL_TASKS {
        let task_dir = models_dir.join(task);
        if !task_dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&task_dir)? {
            let entry = entry?;
            let model_dir = entry.path();
            if !model_dir.is_dir() {
                continue;
            }
            let manifest_path = model_dir.join("model.json");
            if !manifest_path.is_file() {
                continue;
            }
            plugins.push(parse_model_dir(task, &model_dir, &manifest_path, probe));
        }
    }
    plugins.sort_by(|a, b| a.task.cmp(&b.task).then_with(|| a.id.cmp(&b.id)));
    let mut counts = HashMap::new();
    for m in &plugins {
        *counts.entry((m.task.clone(), m.id.clone())).or_insert(0) += 1;
    }
    for m in &mut plugins {
        if counts[&(m.task.clone(), m.id.clone())] > 1 {
            m.weights_ready = false;
            m.error = Some("同一任务存在重复模型 ID，请修改清单后重新扫描".into());
        }
    }
    Ok(plugins)
}

fn parse_model_dir<'a>(
    expected_task: &str,
    model_dir: &Path,
    manifest_path: &Path,
    probe: Option<SecretProbe<'a>>,
) -> ModelPluginInfo {
    let fallback_id = model_dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    let raw = match fs::read_to_string(manifest_path) {
        Ok(s) => s,
        Err(e) => return invalid_info(expected_task, fallback_id, model_dir, format!("读取 model.json 失败: {e}")),
    };
    let manifest: ModelManifest = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => return invalid_info(expected_task, fallback_id, model_dir, format!("解析 model.json 失败: {e}")),
    };
    if !credentials::is_valid_plugin_id(&manifest.id) {
        return invalid_info(
            expected_task,
            fallback_id,
            model_dir,
            "model.json 的 id 仅允许 1..64 位 ASCII 字母数字及 - _ . 字符".to_string(),
        );
    }
    if !matches!(manifest.backend.as_str(), "ort" | "candle" | "http_plugin") {
        return invalid_info(expected_task, manifest.id, model_dir, format!("不支持的 backend 类型: {}", manifest.backend));
    }
    if manifest.task != expected_task {
        return invalid_info(expected_task, manifest.id, model_dir, format!("目录分类 ({expected_task}) 与 task ({}) 不一致", manifest.task));
    }
    let combo_ok = matches!(
        (manifest.task.as_str(), manifest.backend.as_str()),
        ("detector", "ort")
            | ("ocr", "ort")
            | ("inpaint", "candle" | "http_plugin")
            | ("upscale", "ort" | "http_plugin")
    );
    if !combo_ok {
        return invalid_info(
            expected_task,
            manifest.id,
            model_dir,
            format!("任务 `{}` 不支持 `{}` 后端", manifest.task, manifest.backend),
        );
    }

    let is_http_plugin = manifest.backend == "http_plugin";
    let mut weights_ready = is_http_plugin || !manifest.files.is_empty();
    let mut total_bytes: u64 = 0;
    let mut issues = Vec::new();
    let mut sha_checked = 0;
    let mut sha_all_ok = true;
    if is_http_plugin {
        let ep_ok = manifest
            .defaults
            .as_ref()
            .and_then(|d| d.get("endpoint"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"));
        if !ep_ok {
            weights_ready = false;
            issues.push("http_plugin 插件必须在 defaults.endpoint 声明 http(s):// 服务地址".to_string());
        }
    } else if manifest.files.is_empty() {
        issues.push("model.json 未声明任何权重文件 (files 为空)".to_string());
    }

    for f in &manifest.files {
        if !is_safe_rel_model_path(&f.path) {
            weights_ready = false;
            issues.push(format!("非法路径: {}", f.path));
            continue;
        }
        let target = model_dir.join(&f.path);
        match fs::metadata(&target) {
            Ok(meta) if meta.is_file() => {
                total_bytes += meta.len();
                let (mtime_secs, mtime_nanos) = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| (d.as_secs(), d.subsec_nanos()))
                    .unwrap_or((0, 0));
                if let Some(expected_sha) = f.sha256.as_deref().map(str::trim) {
                    if !expected_sha.is_empty() && !expected_sha.starts_with('<') {
                        sha_checked += 1;
                        match verify_file_sha256(&target, expected_sha, mtime_secs, mtime_nanos, meta.len()) {
                            Ok(true) => {}
                            Ok(false) => {
                                weights_ready = false;
                                sha_all_ok = false;
                                issues.push(format!("SHA-256 校验失败: {}", f.path));
                            }
                            Err(e) => {
                                weights_ready = false;
                                sha_all_ok = false;
                                issues.push(format!("读取权重失败 ({}): {e}", f.path));
                            }
                        }
                    }
                }
            }
            _ => {
                weights_ready = false;
                issues.push(format!("缺少权重文件: {}", f.path));
            }
        }
    }

    // 只有 http_plugin 插件需要知道凭据在不在；凭据只经调用方给的探测函数读，本函数不直接碰凭据管理器
    let has_secret = if is_http_plugin {
        manifest.defaults.as_ref()
            .and_then(|v| v.get("endpoint")?.as_str())
            .and_then(|url| probe.map(|probe| probe(&manifest.task, &manifest.id, url)))
    } else {
        None
    };

    ModelPluginInfo {
        id: manifest.id,
        name: manifest.name,
        task: manifest.task,
        backend: manifest.backend,
        arch: manifest.arch,
        languages: manifest.languages,
        dir_path: model_dir.to_string_lossy().to_string(),
        weights_ready,
        sha256_verified: if !sha_all_ok { Some(false) } else { (sha_checked > 0 && sha_checked == manifest.files.len()).then_some(true) },
        total_bytes,
        files: manifest.files,
        input: manifest.input,
        defaults: manifest.defaults,
        has_secret,
        error: (!issues.is_empty()).then(|| issues.join("; ")),
    }
}

fn invalid_info(task: &str, id: String, model_dir: &Path, err: String) -> ModelPluginInfo {
    ModelPluginInfo {
        id: id.clone(),
        name: id,
        task: task.to_string(),
        backend: "unknown".to_string(),
        arch: "unknown".to_string(),
        languages: Vec::new(),
        dir_path: model_dir.to_string_lossy().to_string(),
        weights_ready: false,
        sha256_verified: None,
        total_bytes: 0,
        files: Vec::new(),
        input: None,
        defaults: None,
        has_secret: None,
        error: Some(err),
    }
}

/// 统一从已扫描校验的文件清单中解析插件模型文件（严守相对路径安全校验，不再重复解析 model.json）
pub fn resolve_plugin_file(
    info: &ModelPluginInfo,
    role: &str,
    ext_fallback: &str,
    default_name: &str,
) -> PathBuf {
    let dir = Path::new(&info.dir_path);
    let pick_safe = |rel: &str| -> Option<PathBuf> {
        is_safe_rel_model_path(rel).then(|| dir.join(rel)).filter(|p| p.is_file())
    };
    if let Some(f) = info.files.iter().find(|f| f.role == role) {
        if let Some(p) = pick_safe(&f.path) {
            return p;
        }
    }
    if !ext_fallback.is_empty() {
        if let Some(f) = info.files.iter().find(|f| f.path.ends_with(ext_fallback)) {
            if let Some(p) = pick_safe(&f.path) {
                return p;
            }
        }
    }
    dir.join(default_name)
}
