use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::books::normalize_import_opts;
use crate::db::models::BookSummary;
use crate::error::{AppError, AppResult};
use crate::media::importer;
use crate::media::webtoon_seam::WebtoonSplitOptions;
use crate::media::webtoon_split::{split_webtoon_to_dir, WebtoonSplitReport, WebtoonSplitSource};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct WebtoonSplitImportInput {
    pub source_type: String,
    pub paths: Vec<String>,
    pub output_dir: String,
    pub language_hint: Option<String>,
    pub sfx_policy: Option<String>,
    #[serde(default)]
    pub options: WebtoonSplitOptions,
}

#[derive(Debug, Serialize)]
pub struct WebtoonSplitImportResult {
    pub book: BookSummary,
    pub report: WebtoonSplitReport,
}

fn build_source_and_title(input: &WebtoonSplitImportInput) -> AppResult<(WebtoonSplitSource, Option<String>)> {
    match input.source_type.as_str() {
        "folder" => {
            let folder = input
                .paths
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| AppError::Validation("请选择条漫源文件夹".into()))?;
            let title = folder
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty());
            Ok((WebtoonSplitSource::Folder(folder), title))
        }
        "images" => {
            if input.paths.is_empty() {
                return Err(AppError::Validation("请至少选择一张条漫图片".into()));
            }
            let bufs: Vec<PathBuf> = input.paths.iter().map(PathBuf::from).collect();
            let title = Path::new(&bufs[0])
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| format!("{} (条漫切图)", s.to_string_lossy()))
                .or_else(|| Some("条漫智能切图".to_string()));
            Ok((WebtoonSplitSource::Images(bufs), title))
        }
        other => Err(AppError::Validation(format!("不支持的条漫切图来源类型: {other}"))),
    }
}

fn handle_split_failure(err: AppError, out_path: &Path, created_new: bool) -> AppError {
    if created_new {
        if out_path.exists() {
            let _ = fs::remove_dir_all(out_path);
        }
        return err;
    }
    let has_partial = out_path.is_dir()
        && fs::read_dir(out_path).ok().is_some_and(|mut it| it.next().is_some());
    if has_partial {
        AppError::Validation(format!("{err}（目标目录已写入部分未完成文件，请清空该目录或更换新目录后重试）"))
    } else {
        err
    }
}

/// 智能留白切图并另存到独立目录后只读导入书架（绝不修改原文件）
#[tauri::command]
pub async fn smart_split_import_webtoon(
    state: State<'_, AppState>,
    input: WebtoonSplitImportInput,
) -> AppResult<WebtoonSplitImportResult> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (source, title_override) = build_source_and_title(&input)?;
        let out_path = PathBuf::from(input.output_dir.trim());
        let (lang, sfx) = normalize_import_opts(&db, input.language_hint, input.sfx_policy);
        let pre_exists = out_path.exists();
        let (report, created_new) = match split_webtoon_to_dir(&db, &source, &out_path, &input.options) {
            Ok(res) => res,
            Err(err) => return Err(handle_split_failure(err, &out_path, !pre_exists)),
        };
        match importer::import_folder_with_title(&db, &out_path, lang, sfx, title_override) {
            Ok(book) => Ok(WebtoonSplitImportResult { book, report }),
            Err(err) => Err(handle_split_failure(err, &out_path, created_new)),
        }
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}
