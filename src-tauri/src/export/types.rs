//! 导出流水线在「会话 → 暂存 → 提交」各阶段之间传递的数据结构

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::chapter_layout::ExportChapterMap;
use crate::export::comic_info::ExportBookMeta;
use crate::export::export_fs::{canonical_with_filename, commit_export_file, file_identity, validate_export_output_path};
use crate::export::pdf_text::PdfTextRun;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct BeginExportInput {
    pub book_id: String,
    pub export_format: String,
    pub image_format: String,
    pub upscale_enabled: bool,
    #[serde(default = "default_true")]
    pub include_text: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub page_count: usize,
    pub total_bytes: u64,
}

/// 已落盘到会话临时目录的一页
pub(crate) struct StoredExportPage {
    pub(crate) page_index: usize,
    pub(crate) page_id: String,
    /// 排版快照所在的源位图尺寸（超分只改变落盘图像的像素数，不改变它）
    pub(crate) source_width: u32,
    pub(crate) source_height: u32,
    pub(crate) file_path: PathBuf,
    pub(crate) regions: Vec<RegionItem>,
    pub(crate) text_runs: Option<Vec<PdfTextRun>>,
}

/// 进入封装后不再变动的会话快照：页面已从会话取出，写出成品期间无需持有会话锁
pub(crate) struct FinalizeJob {
    pub(crate) export_format: String,
    pub(crate) include_text: bool,
    pub(crate) target: ExportTarget,
    pub(crate) pages: Vec<StoredExportPage>,
    pub(crate) chapter_map: ExportChapterMap,
    pub(crate) book_meta: ExportBookMeta,
    pub(crate) cancelled: Arc<AtomicBool>,
}

/// 保存对话框确认时的路径和文件状态，随令牌或会话持有直到提交。
#[derive(Debug, Clone)]
pub(crate) struct ExportTarget {
    selected_path: PathBuf,
    path: PathBuf,
    snapshot: TargetSnapshot,
    directory_parent_identity: Option<(u64, u64)>,
}

impl ExportTarget {
    pub(crate) fn capture(selected_path: PathBuf) -> AppResult<Self> {
        let path = canonical_with_filename(&selected_path)?;
        let snapshot = TargetSnapshot::capture(&path)?;
        Ok(Self { selected_path, path, snapshot, directory_parent_identity: None })
    }

    #[cfg(test)]
    pub(crate) fn capture_image_directory(parent: PathBuf, book_title: &str) -> AppResult<Self> {
        Self::capture_output_directory(parent, "图片", book_title)
    }

    pub(crate) fn capture_output_directory(parent: PathBuf, prefix: &str, book_title: &str) -> AppResult<Self> {
        let selected_path = parent.join(super::image_directory::prefixed_folder_name(prefix, book_title));
        let path = canonical_with_filename(&selected_path)?;
        if TargetSnapshot::capture(&path)? != TargetSnapshot::Missing {
            return Err(AppError::Validation("导出文件夹已存在，请选择其他保存位置".into()));
        }
        let identity = path.parent().and_then(file_identity)
            .ok_or_else(|| AppError::Validation("无法确认导出位置的物理身份".into()))?;
        Ok(Self { selected_path, path, snapshot: TargetSnapshot::Missing, directory_parent_identity: Some(identity) })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn is_directory(&self) -> bool {
        self.directory_parent_identity.is_some()
    }

    pub(super) fn validate_parent(&self) -> AppResult<()> {
        if let Some(identity) = self.directory_parent_identity {
            let parent = self.path.parent().unwrap_or(&self.path);
            if parent.canonicalize().as_deref().ok() != Some(parent) || file_identity(parent) != Some(identity) {
                return Err(AppError::Validation("图片导出位置在选择后发生变化，请重新选择".into()));
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self, db: &DbManager) -> AppResult<()> {
        self.validate_parent()?;
        let path = validate_export_output_path(db, &self.selected_path)?;
        if path != self.path || TargetSnapshot::capture(&path)? != self.snapshot {
            return Err(AppError::Validation(
                "导出目标在选择后发生变化，已拒绝覆盖，请重新选择保存位置".into(),
            ));
        }
        Ok(())
    }
}

/// 物理身份用于区别同长度、同修改时间的不同文件。
#[derive(Debug, Clone, PartialEq, Eq)]
enum TargetSnapshot {
    Missing,
    Present { identity: (u64, u64), modified: SystemTime, len: u64 },
}

impl TargetSnapshot {
    fn capture(path: &Path) -> AppResult<Self> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => {
                let identity = file_identity(path).ok_or_else(|| {
                    AppError::Validation("无法读取导出目标的物理身份（已拒绝覆盖）".into())
                })?;
                Ok(Self::Present { identity, modified: meta.modified()?, len: meta.len() })
            }
            Ok(_) => Err(AppError::Validation("导出目标已存在且不是普通文件（已拒绝覆盖）".into())),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Self::Missing),
            Err(err) => Err(err.into()),
        }
    }
}

/// 已写出、尚未提交到目标位置的导出成品；未经提交即丢弃时自动清理临时文件
pub(crate) struct StagedExport {
    tmp_path: PathBuf,
    target: ExportTarget,
    page_count: usize,
    image_directory: Option<super::image_directory::StagedImageDirectory>,
}

impl StagedExport {
    pub(crate) fn new(tmp_path: PathBuf, target: ExportTarget, page_count: usize) -> Self {
        Self {
            tmp_path,
            target,
            page_count,
            image_directory: None,
        }
    }

    pub(super) fn new_images(
        directory: super::image_directory::StagedImageDirectory, target: ExportTarget, page_count: usize,
    ) -> Self {
        Self { tmp_path: directory.path().to_path_buf(), target, page_count, image_directory: Some(directory) }
    }

    pub(crate) fn tmp_path(&self) -> &Path {
        &self.tmp_path
    }

    /// 在提交边界复验选定的目标，再替换为暂存的成品。
    pub(crate) fn commit(self, db: &DbManager) -> AppResult<ExportResult> {
        let total_bytes = if let Some(directory) = &self.image_directory {
            directory.commit(db, &self.target)?
        } else {
            let total_bytes = fs::metadata(&self.tmp_path)?.len();
            commit_export_file(db, &self.tmp_path, &self.target)?;
            total_bytes
        };
        Ok(ExportResult {
            page_count: self.page_count,
            total_bytes,
        })
    }
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        // 提交成功后临时文件已被重命名，此处删除落空属正常情况
        if self.image_directory.is_none() {
            let _ = fs::remove_file(&self.tmp_path);
        }
    }
}
