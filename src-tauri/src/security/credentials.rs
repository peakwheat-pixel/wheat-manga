use keyring::Entry;

use crate::error::{AppError, AppResult};

const SERVICE_NAME: &str = "wheat-translator";
const LEGACY_SERVICE_NAME: &str = "NewMangaV2";

fn entry_for(account: &str) -> AppResult<Entry> {
    Entry::new(SERVICE_NAME, account).map_err(|e| AppError::Keyring(e.to_string()))
}

fn legacy_entry_for(account: &str) -> AppResult<Entry> {
    Entry::new(LEGACY_SERVICE_NAME, account).map_err(|e| AppError::Keyring(e.to_string()))
}

pub fn is_valid_plugin_id(id: &str) -> bool {
    let len = id.len();
    (1..=64).contains(&len)
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn provider_account(provider_id: &str) -> String {
    format!("provider:{provider_id}")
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
        .map_err(|e| AppError::Keyring(e.to_string()))?;
    // 写入新服务键后顺手清理旧服务键，防止后续读取歧义
    if let Ok(legacy) = legacy_entry_for(account) {
        let _ = legacy.delete_credential();
    }
    Ok(())
}

pub fn delete_secret(account: &str) -> AppResult<()> {
    match entry_for(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(AppError::Keyring(e.to_string())),
    }
    if let Ok(legacy) = legacy_entry_for(account) {
        let _ = legacy.delete_credential();
    }
    Ok(())
}

pub(crate) fn read_record(account: &str) -> AppResult<Option<String>> {
    match entry_for(account)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => match legacy_entry_for(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Keyring(e.to_string())),
        },
        Err(e) => Err(AppError::Keyring(e.to_string())),
    }
}

fn mask_token_prefix(input: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let needle = prefix.to_ascii_lowercase();
    let mut i = 0;
    while i < input.len() {
        if lower[i..].starts_with(&needle) {
            let start_tok = i + prefix.len();
            out.push_str(&input[i..start_tok]);
            let mut end_tok = start_tok;
            while end_tok < input.len() {
                let b = input.as_bytes()[end_tok];
                if b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b',' | b';' | b'&' | b')' | b']' | b'}') {
                    break;
                }
                end_tok += 1;
            }
            if end_tok > start_tok {
                out.push_str("[REDACTED]");
                i = end_tok;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 脱敏远端错误或连接异常文本：抹除已知密钥、Bearer/sk-/查询参数 token 并限制长度
pub fn sanitize_remote_error(raw: &str, secrets: &[&str]) -> String {
    let mut s = raw.replace(['\r', '\n', '\t'], " ");
    for sec in secrets {
        let trimmed = sec.trim();
        if trimmed.len() >= 3 {
            s = s.replace(trimmed, "[REDACTED]");
        }
    }
    for prefix in ["Bearer ", "sk-", "api_key=", "apikey=", "token=", "access_token=", "key="] {
        s = mask_token_prefix(&s, prefix);
    }
    s.chars().take(160).collect()
}

/// 应用认可的远端错误码（OpenAI 兼容端点常见取值）。只有命中此表的代码才会被回显到界面
/// 或写入页面错误；其余远端自定义值一律丢弃——它们可以携带漫画原文等任意内容
const KNOWN_REMOTE_ERROR_CODES: &[&str] = &[
    "invalid_api_key",
    "invalid_request_error",
    "authentication_error",
    "permission_error",
    "not_found_error",
    "not_found",
    "rate_limit_exceeded",
    "insufficient_quota",
    "quota_exceeded",
    "billing_error",
    "billing_not_active",
    "model_not_found",
    "context_length_exceeded",
    "content_policy_violation",
    "content_filter",
    "request_too_large",
    "timeout_error",
    "overloaded_error",
    "server_error",
    "api_error",
    "internal_error",
    "internal_server_error",
    "service_unavailable",
];

fn known_error_code<'a>(value: &'a str, secrets: &[&str]) -> Option<&'a str> {
    let matched = KNOWN_REMOTE_ERROR_CODES.iter().copied().find(|known| *known == value)?;
    let leaks_secret = secrets.iter().any(|s| !s.trim().is_empty() && matched.contains(s.trim()));
    (!leaks_secret).then_some(matched)
}

/// 从纯小写文本中提取 `1655 mib free < 2048 mib` 形式的两个纯数值
fn extract_ram_low_mib(lower: &str) -> Option<(u64, u64)> {
    let idx = lower.find("mib free")?;
    let before = lower[..idx].trim_end();
    let free_str: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let free = free_str.parse::<u64>().ok()?;
    let after = &lower[idx + "mib free".len()..];
    let lt_idx = after.find('<')?;
    let rest = after[lt_idx + 1..].trim_start();
    let guard_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let guard = guard_str.parse::<u64>().ok()?;
    Some((free, guard))
}

/// 仅匹配受控白名单技术故障模式，绝不原样拼接远端或本地任意错误正文
fn classify_http_error_hint(raw_body: &str) -> Option<String> {
    let msg = serde_json::from_str::<serde_json::Value>(raw_body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message"))
                .or_else(|| v.get("message"))
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| raw_body.to_string());
    let lower = msg.to_ascii_lowercase();
    if lower.contains("ram low") {
        return Some(match extract_ram_low_mib(&lower) {
            Some((free, guard)) => format!(
                "本机可用内存不足（剩余 {free} MiB，低于保护线 {guard} MiB），请关闭部分后台程序或调整服务内存保留值"
            ),
            None => "本机可用内存不足，低于服务保护阈值，请关闭部分后台程序".to_string(),
        });
    }
    if lower.contains("cuda out of memory")
        || lower.contains("not enough vram")
        || lower.contains("insufficient vram")
        || (lower.contains("vram") && lower.contains("out of memory"))
    {
        return Some("显卡显存不足（OOM），请释放显存或缩小模型上下文".to_string());
    }
    if lower.contains("out of memory")
        || lower.contains("cannot allocate memory")
        || lower.contains("memory allocation failed")
    {
        return Some("系统内存不足（OOM），请关闭部分后台程序后重试".to_string());
    }
    if lower.contains("engine died") || lower.contains("engine stuck") || lower.contains("engine is not running") {
        return Some("本机模型引擎异常退出或未就绪，请检查本机服务状态".to_string());
    }
    if lower.contains("model_busy")
        || lower.contains("model is busy")
        || lower.contains("queue full")
        || lower.contains("server busy")
        || lower.contains("overloaded")
    {
        return Some("模型服务当前繁忙，请稍后重试".to_string());
    }
    None
}

/// 构造安全 HTTP 错误摘要：绝不原文拼接远端错误正文，远端错误码及故障提示仅在命中白名单时回显
pub fn safe_http_error_summary(prefix: &str, status: reqwest::StatusCode, raw_body: &str, secrets: &[&str]) -> String {
    let code_opt = serde_json::from_str::<serde_json::Value>(raw_body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("code").or_else(|| e.get("type")))
                .or_else(|| v.get("code"))
                .and_then(|c| c.as_str())
                .map(str::trim)
                .and_then(|c| known_error_code(c, secrets))
                .map(str::to_string)
        });
    let base = match code_opt {
        Some(code) => format!("{prefix} (HTTP {}, code: {code})", status.as_u16()),
        None => format!("{prefix} (HTTP {})", status.as_u16()),
    };
    match classify_http_error_hint(raw_body) {
        Some(hint) => format!("{base}：{hint}"),
        None => base,
    }
}
