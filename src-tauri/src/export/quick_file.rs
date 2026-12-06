use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use uuid::Uuid;

use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::{commit_export_file, validate_export_output_path};

pub const MAX_QUICK_EXPORT_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_TEXT_EXCHANGE_BYTES: usize = 32 * 1024 * 1024;

/// 解码 HTTP Header 中由前端 `encodeURIComponent` 编码的本地输出路径
pub fn percent_decode_header_path(raw: &str) -> AppResult<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(AppError::Validation("导出路径头部编码不完整".to_string()));
            }
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or_else(|| AppError::Validation("导出路径头部包含非法转义".to_string()))?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or_else(|| AppError::Validation("导出路径头部包含非法转义".to_string()))?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out)
        .map_err(|_| AppError::Validation("导出路径头部不是有效 UTF-8".to_string()))?;
    if decoded.trim().is_empty() || decoded.contains('\0') {
        return Err(AppError::Validation("导出路径为空或包含非法空字节".to_string()));
    }
    Ok(decoded)
}

/// 复用 export_fs 来源与数据目录防覆盖校验，安全落盘导出字节（单页 PNG / 校对文本）
pub fn write_safe_file_bytes(
    db: &DbManager,
    output_path: &Path,
    bytes: &[u8],
    max_bytes: usize,
) -> AppResult<usize> {
    if bytes.is_empty() {
        return Err(AppError::Validation("写入文件内容不能为空".to_string()));
    }
    if bytes.len() > max_bytes {
        return Err(AppError::Validation(format!(
            "导出文件超出 {}MB 安全上限",
            max_bytes / (1024 * 1024)
        )));
    }
    let canon_dest = validate_export_output_path(db, output_path)?;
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
    commit_export_file(db, &tmp, &canon_dest)?;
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
