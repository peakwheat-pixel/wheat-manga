use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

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
    pub total_bytes: u64,
    pub error: Option<String>,
}

/// 扫描外置 models/{detector,ocr,inpaint,upscale}/<model-id>/model.json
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
    let mut missing = Vec::new();

    for f in &manifest.files {
        if f.path.contains("..") || Path::new(&f.path).is_absolute() {
            weights_ready = false;
            missing.push(f.path.clone());
            continue;
        }
        let target = model_dir.join(&f.path);
        match fs::metadata(&target) {
            Ok(meta) if meta.is_file() => {
                total_bytes += meta.len();
            }
            _ => {
                weights_ready = false;
                missing.push(f.path.clone());
            }
        }
    }

    let error = if weights_ready {
        None
    } else {
        Some(format!("缺少权重文件: {}", missing.join(", ")))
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
        total_bytes,
        error,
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
        total_bytes: 0,
        error: Some(err),
    }
}
