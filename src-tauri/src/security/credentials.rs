use keyring::Entry;

use crate::error::{AppError, AppResult};

const SERVICE_NAME: &str = "NewMangaV2";

fn entry_for(account: &str) -> AppResult<Entry> {
    Entry::new(SERVICE_NAME, account).map_err(|e| AppError::Keyring(e.to_string()))
}

pub fn provider_account(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

pub fn is_valid_plugin_id(id: &str) -> bool {
    let len = id.len();
    (1..=64).contains(&len)
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn http_plugin_account(model_id: &str) -> String {
    format!("http_plugin:{model_id}")
}

pub fn http_plugin_account_scoped(task: &str, model_id: &str) -> String {
    format!("http_plugin:{task}:{model_id}")
}

/// 写入 API Key 到系统凭据管理器（严禁落入 SQLite 或 JSON）
pub fn set_secret(account: &str, secret: &str) -> AppResult<()> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return delete_secret(account);
    }
    entry_for(account)?
        .set_password(trimmed)
        .map_err(|e| AppError::Keyring(e.to_string()))
}

pub fn delete_secret(account: &str) -> AppResult<()> {
    match entry_for(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::Keyring(e.to_string())),
    }
}

/// 仅检测凭据是否存在，绝不将明文回传给前端
pub fn has_secret(account: &str) -> bool {
    entry_for(account)
        .and_then(|entry| entry.get_password().map_err(|e| AppError::Keyring(e.to_string())))
        .map(|val| !val.is_empty())
        .unwrap_or(false)
}

/// 仅供 Rust 后台翻译/插件请求读取凭据，严禁向前端或日志输出明文
pub fn get_secret(account: &str) -> Option<String> {
    entry_for(account)
        .ok()
        .and_then(|entry| entry.get_password().ok())
        .filter(|val| !val.trim().is_empty())
}
