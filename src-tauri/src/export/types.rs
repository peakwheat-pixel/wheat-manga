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
    pub(crate) pages: Vec<StoredExportPage>,
}

/// 已写出、尚未提交到目标位置的导出成品；未经提交即丢弃时自动清理临时文件
pub(crate) struct StagedExport {
    tmp_path: PathBuf,
    output_path: PathBuf,
    page_count: usize,
}

impl StagedExport {
    pub(crate) fn new(tmp_path: PathBuf, output_path: PathBuf, page_count: usize) -> Self {
        Self {
            tmp_path,
            output_path,
            page_count,
        }
    }

    pub(crate) fn tmp_path(&self) -> &Path {
        &self.tmp_path
    }

    /// 在与导入相同的提交边界锁下复验来源并原子替换目标
    pub(crate) fn commit(self, db: &DbManager) -> AppResult<ExportResult> {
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
