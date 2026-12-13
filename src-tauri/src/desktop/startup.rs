//! 开机启动取自当前用户的 Run 项，不随书库备份迁移。
use crate::error::{AppError, AppResult};
use std::collections::HashMap;
#[cfg(windows)]
use winreg::{enums::*, RegKey};

#[cfg(windows)]
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const NAME: &str = "NewMangaV2";

#[cfg(windows)]
fn command() -> AppResult<String> {
    let exe = std::env::current_exe()?;
    Ok(format!(
        "\"{}\"",
        exe.to_str()
            .ok_or_else(|| AppError::Validation("程序路径无效".into()))?
    ))
}

pub fn read(settings: &mut HashMap<String, serde_json::Value>) {
    #[cfg(windows)]
    let enabled = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .and_then(|key| key.get_value::<String, _>(NAME))
        .ok()
        .is_some_and(|v| command().is_ok_and(|cmd| cmd.eq_ignore_ascii_case(&v)));
    #[cfg(not(windows))]
    let enabled = false;
    settings.insert("desktop.autostart".into(), enabled.into());
    settings.insert("desktop.autostart_available".into(), cfg!(windows).into());
}

#[cfg(windows)]
pub fn set(enabled: bool) -> AppResult<()> {
    let cmd = command()?;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if enabled {
        if cmd.encode_utf16().count() > 260 {
            return Err(AppError::Validation("程序路径过长，无法注册开机启动".into()));
        }
        key.set_value(NAME, &cmd)?;
    } else if key
        .get_value::<String, _>(NAME)
        .is_ok_and(|s| s.eq_ignore_ascii_case(&cmd))
    {
        key.delete_value(NAME)?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set(_: bool) -> AppResult<()> {
    Err(AppError::Validation("仅 Windows 支持开机启动".into()))
}
