//! 导出流水线在「会话 → 暂存 → 提交」各阶段之间传递的数据结构

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::AppResult;
use crate::export::export_fs::commit_export_file;
use crate::export::pdf_text::PdfTextRun;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct BeginExportInput {
    pub book_id: String,
    pub export_format: String,
    pub image_format: String,
    pub output_path: String,
    pub upscale_enabled: bool,
    #[serde(default = "default_true")]
    pub include_text: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub output_path: String,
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
    pub(crate) output_path: PathBuf,
    pub(crate) target_snapshot: TargetSnapshot,
    pub(crate) pages: Vec<StoredExportPage>,
}

/// 会话开始时导出目标文件的状态。保存对话框确认覆盖之后到提交之前可能相隔数分钟，
/// 期间目标若被别的程序新建或改写，提交时据此拒绝覆盖
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TargetSnapshot {
    Missing,
    Present { modified_nanos: u128, len: u64 },
}

impl TargetSnapshot {
    pub(crate) fn capture(path: &Path) -> Self {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => TargetSnapshot::Present {
                modified_nanos: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos()),
                len: meta.len(),
            },
            Err(_) => TargetSnapshot::Missing,
        }
    }

    /// 目标文件与快照不一致（被新建或改写）即拒绝
    pub(crate) fn ensure_unchanged(&self, path: &Path) -> crate::error::AppResult<()> {
        if TargetSnapshot::capture(path) == *self {
            return Ok(());
        }
        Err(crate::error::AppError::Validation(
            "导出目标文件在导出期间被新建或修改，已拒绝覆盖，请另存为其他文件名".into(),
        ))
    }
}

/// 已写出、尚未提交到目标位置的导出成品；未经提交即丢弃时自动清理临时文件
pub(crate) struct StagedExport {
    tmp_path: PathBuf,
    output_path: PathBuf,
    target_snapshot: TargetSnapshot,
    page_count: usize,
}

impl StagedExport {
    pub(crate) fn new(tmp_path: PathBuf, output_path: PathBuf, target_snapshot: TargetSnapshot, page_count: usize) -> Self {
        Self {
            tmp_path,
            output_path,
            target_snapshot,
            page_count,
        }
    }

    pub(crate) fn tmp_path(&self) -> &Path {
        &self.tmp_path
    }

    /// 先确认目标文件仍是会话开始时的那个，再在与导入相同的提交边界锁下复验来源并原子替换
    pub(crate) fn commit(self, db: &DbManager) -> AppResult<ExportResult> {
        self.target_snapshot.ensure_unchanged(&self.output_path)?;
        commit_export_file(db, &self.tmp_path, &self.output_path)?;
        let meta = std::fs::metadata(&self.output_path)?;
        Ok(ExportResult {
            output_path: self.output_path.to_string_lossy().to_string(),
            page_count: self.page_count,
            total_bytes: meta.len(),
        })
    }
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        // 提交成功后临时文件已被重命名，此处删除落空属正常情况
        let _ = std::fs::remove_file(&self.tmp_path);
    }
}
