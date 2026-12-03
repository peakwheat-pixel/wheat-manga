use std::path::Path;
use std::process::Command;

use crate::error::{AppError, AppResult};

/// 在系统文件管理器中定位原图/原文件或打开目录（仅只读展示）
pub fn reveal_path(target: &Path) -> AppResult<()> {
    if !target.exists() {
        return Err(AppError::NotFound(format!(
            "路径不存在: {}",
            target.display()
        )));
    }

    #[cfg(target_os = "windows")]
    {
        if target.is_file() {
            Command::new("explorer")
                .arg(format!("/select,{}", target.display()))
                .spawn()?;
        } else {
            Command::new("explorer").arg(target).spawn()?;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if target.is_file() {
            Command::new("open").arg("-R").arg(target).spawn()?;
        } else {
            Command::new("open").arg(target).spawn()?;
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if target.is_file() {
            target.parent().unwrap_or(target)
        } else {
            target
        };
        Command::new("xdg-open").arg(dir).spawn()?;
    }

    Ok(())
}
