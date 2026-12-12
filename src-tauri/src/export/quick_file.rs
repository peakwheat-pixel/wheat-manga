use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use uuid::Uuid;

use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::commit_export_file;
use crate::export::types::ExportTarget;

pub const MAX_QUICK_EXPORT_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_TEXT_EXCHANGE_BYTES: usize = 32 * 1024 * 1024;

/// 复用 export_fs 来源与数据目录防覆盖校验，安全落盘导出字节（单页 PNG / 校对文本）
pub(crate) fn write_safe_file_bytes(
    db: &DbManager,
    target: &ExportTarget,
    bytes: &[u8],
    max_bytes: usize,
) -> AppResult<usize> {
    if target.is_directory() {
        return Err(AppError::Validation("单文件导出需要从保存对话框选择文件".into()));
    }
    if bytes.is_empty() {
        return Err(AppError::Validation("写入文件内容不能为空".to_string()));
    }
    if bytes.len() > max_bytes {
        return Err(AppError::Validation(format!(
            "导出文件超出 {}MB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    target.validate(db)?;
    let canon_dest = target.path();
    let parent = canon_dest
        .parent()
        .ok_or_else(|| AppError::Validation("导出路径缺少有效父目录".to_string()))?;
    let fname = canon_dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export");
    let tmp = parent.join(format!(".{fname}.{}.nmv2-tmp", Uuid::new_v4()));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Io(e));
    }
    commit_export_file(db, &tmp, target)?;
    Ok(bytes.len())
}

/// 安全读取校对文本导入文件（仅限 .json / .txt 普通文件且 <= 32MB，自动剥离 UTF-8 BOM）
pub fn read_import_text_file(input_path: &Path) -> AppResult<String> {
    let ext = input_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if !matches!(ext.as_deref(), Some("json" | "txt")) {
        return Err(AppError::Validation("仅支持导入 .json 或 .txt 校对文本文件".to_string()));
    }
    if !input_path.is_file() {
        return Err(AppError::NotFound(format!("未找到导入文本文件: {}", input_path.display())));
    }
    let file = File::open(input_path)?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXT_EXCHANGE_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_TEXT_EXCHANGE_BYTES {
        return Err(AppError::Validation("导入文本文件超出 32MB 安全上限".to_string()));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| AppError::Validation("导入文本文件不是有效的 UTF-8 编码".to_string()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}
