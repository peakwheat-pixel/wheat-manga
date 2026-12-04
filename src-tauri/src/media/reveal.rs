use std::path::Path;
use std::process::Command;

use crate::error::{AppError, AppResult};

fn to_display_path(target: &Path) -> String {
    crate::media::importer::normalize_path_str(target)
}

/// 在系统文件管理器中定位原图/原文件或打开目录（仅只读展示）
pub fn reveal_path(target: &Path) -> AppResult<()> {
    if !target.exists() {
        return Err(AppError::NotFound(format!(
            "路径不存在: {}",
            target.display()
        )));
    }

    let clean = to_display_path(target);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        if target.is_file() {
            Command::new("explorer")
                .raw_arg(format!("/select,\"{}\"", clean))
                .spawn()?;
        } else {
            Command::new("explorer").arg(&clean).spawn()?;
        }
    }

    #[cfg(target_os = "macos")]
    {
        if target.is_file() {
            Command::new("open").arg("-R").arg(&clean).spawn()?;
        } else {
            Command::new("open").arg(&clean).spawn()?;
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if target.is_file() {
            Path::new(&clean).parent().unwrap_or_else(|| Path::new(&clean))
        } else {
            Path::new(&clean)
        };
        Command::new("xdg-open").arg(dir).spawn()?;
    }

    Ok(())
}
