use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppResult;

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
    pub input: Option<serde_json::Value>,
    pub defaults: Option<serde_json::Value>,
    pub error: Option<String>,
}

/// 扫描外置 models/{detector,ocr,inpaint,upscale}/<model-id>/model.json 并校验权重与 SHA-256
pub fn scan_models_dir(models_dir: &Path) -> AppResult<Vec<ModelPluginInfo>> {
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
            plugins.push(parse_model_dir(task, &model_dir, &manifest_path));
        }
    }
    plugins.sort_by(|a, b| a.task.cmp(&b.task).then_with(|| a.id.cmp(&b.id)));
    Ok(plugins)
}

fn parse_model_dir(expected_task: &str, model_dir: &Path, manifest_path: &Path) -> ModelPluginInfo {
    let fallback_id = model_dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    let raw = match fs::read_to_string(manifest_path) {
        Ok(s) => s,
        Err(e) => {
            return invalid_info(expected_task, fallback_id, model_dir, format!("读取 model.json 失败: {e}"));
        }
    };

    let manifest: ModelManifest = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => {
            return invalid_info(expected_task, fallback_id, model_dir, format!("解析 model.json 失败: {e}"));
        }
    };

    if !matches!(manifest.backend.as_str(), "ort" | "candle" | "http_plugin") {
        return invalid_info(
            expected_task,
            manifest.id,
            model_dir,
            format!("不支持的 backend 类型: {}", manifest.backend),
        );
    }

    if manifest.task != expected_task {
        return invalid_info(
            expected_task,
            manifest.id,
            model_dir,
            format!("目录分类 ({expected_task}) 与 task ({}) 不一致", manifest.task),
        );
    }

    let mut weights_ready = true;
    let mut total_bytes: u64 = 0;
    let mut issues = Vec::new();
    let mut sha_checked = false;
    let mut sha_all_ok = true;

    for f in &manifest.files {
        if f.path.contains("..") || Path::new(&f.path).is_absolute() {
            weights_ready = false;
            issues.push(format!("非法路径: {}", f.path));
            continue;
        }
        let target = model_dir.join(&f.path);
        match fs::metadata(&target) {
            Ok(meta) if meta.is_file() => {
                total_bytes += meta.len();
                if let Some(expected_sha) = f.sha256.as_deref().map(str::trim) {
                    if !expected_sha.is_empty() && !expected_sha.starts_with('<') {
                        sha_checked = true;
                        match verify_file_sha256(&target, expected_sha) {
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

    ModelPluginInfo {
        id: manifest.id,
        name: manifest.name,
        task: manifest.task,
        backend: manifest.backend,
        arch: manifest.arch,
        languages: manifest.languages,
        dir_path: model_dir.to_string_lossy().to_string(),
        weights_ready,
        sha256_verified: sha_checked.then_some(sha_all_ok),
        total_bytes,
        input: manifest.input,
        defaults: manifest.defaults,
        error: (!issues.is_empty()).then(|| issues.join("; ")),
    }
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(actual.eq_ignore_ascii_case(expected_hex))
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
        input: None,
        defaults: None,
        error: Some(err),
    }
}

/// 统一按 model.json 解析插件模型权重/配置文件路径（优先精确 role，其次扩展名回退）
pub fn resolve_plugin_file(
    info: &ModelPluginInfo,
    role: &str,
    ext_fallback: &str,
    default_name: &str,
) -> std::path::PathBuf {
    let dir = Path::new(&info.dir_path);
    if let Ok(raw) = fs::read_to_string(dir.join("model.json")) {
        if let Ok(m) = serde_json::from_str::<ModelManifest>(&raw) {
            if let Some(f) = m.files.iter().find(|f| f.role == role) {
                let cand = dir.join(&f.path);
                if cand.is_file() {
                    return cand;
                }
            }
            if !ext_fallback.is_empty() {
                if let Some(f) = m.files.iter().find(|f| f.path.ends_with(ext_fallback)) {
                    let cand = dir.join(&f.path);
                    if cand.is_file() {
                        return cand;
                    }
                }
            }
        }
    }
    dir.join(default_name)
}
