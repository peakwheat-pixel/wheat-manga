//! 成品文件的「备份 → 替换 → 回滚」提交
use std::fs;
use std::path::Path;

use uuid::Uuid;

use crate::error::{AppError, AppResult};

pub fn safe_replace_file(tmp_path: &Path, dest: &Path) -> AppResult<()> {
    safe_replace_file_with(tmp_path, dest, |from, to| fs::rename(from, to))
}

/// 安全替换目标文件：若目标已存在则先备份原文件，重命名失败时自动回滚并清理临时文件。
/// 回滚也失败时原文件留在备份位置，备份路径必须写进错误信息告知用户。
/// 重命名操作由调用方传入，测试用它构造「替换失败且回滚也失败」
pub(crate) fn safe_replace_file_with(
    tmp_path: &Path,
    dest: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> AppResult<()> {
    let backup_path = if dest.exists() {
        let fname = dest.file_name().and_then(|s| s.to_str()).unwrap_or("export");
        let bak = dest.with_file_name(format!(".{fname}.nmv2-bak-{}", Uuid::new_v4()));
        if let Err(err) = rename(dest, &bak) {
            let _ = fs::remove_file(tmp_path);
            return Err(AppError::Io(err));
        }
        Some(bak)
    } else {
        None
    };

    if let Err(err) = rename(tmp_path, dest) {
        // 回滚也失败时原文件还在备份位置，不能让它以备份名留在原地而无人知晓
        let rollback_failed = backup_path.as_ref().is_some_and(|bak| rename(bak, dest).is_err());
        let _ = fs::remove_file(tmp_path);
        if rollback_failed {
            let bak = backup_path.as_ref().map_or_else(|| dest.display().to_string(), |b| b.display().to_string());
            return Err(AppError::Io(std::io::Error::other(format!(
                "替换导出成品失败（{err}），且原文件未能改回：原文件已备份为 {bak}，请手动改回原文件名"
            ))));
        }
        return Err(AppError::Io(err));
    }

    if let Some(bak) = backup_path {
        let _ = fs::remove_file(bak);
    }
    Ok(())
}
