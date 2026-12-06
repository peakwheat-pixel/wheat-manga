//! 授权和密钥作为同一个凭据原子保存。备份只能携带地址，不能改变本机授权。
use reqwest::{Client, Url};
use sha2::{Digest, Sha256};
use crate::error::{AppError, AppResult};
use super::credentials;

fn untrusted() -> AppError {
    AppError::Validation("端点尚未在本机授权或旧凭据未绑定地址，请在设置中重新输入密钥并保存。无密钥时请先清除旧凭据。".into())
}

pub fn canonical(raw: &str) -> AppResult<String> {
    let invalid = || AppError::Validation("端点必须是 HTTP(S) 地址，不能含用户名、密码、查询参数或片段".into());
    if raw.contains('\\') || raw.chars().any(char::is_control) { return Err(invalid()); }
    let url = Url::parse(raw.trim()).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https") || !url.has_host() || !url.username().is_empty()
        || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(invalid());
    }
    Ok(url.to_string())
}

pub fn client() -> AppResult<Client> {
    Client::builder().redirect(reqwest::redirect::Policy::none()).build()
        .map_err(|_| AppError::Validation("无法初始化 HTTP 客户端".into()))
}

fn binding(url: &str) -> AppResult<String> {
    Ok(format!("nm2:{:x}", Sha256::digest(canonical(url)?.as_bytes())))
}

fn unpack<'a>(record: &'a str, url: &str) -> AppResult<(bool, &'a str)> {
    let mut fields = record.splitn(3, '\n');
    if fields.next() != Some(binding(url)?.as_str()) { return Err(untrusted()); }
    let vlm = match fields.next() { Some("1") => true, Some("0") => false, _ => return Err(untrusted()) };
    Ok((vlm, fields.next().unwrap_or_default()))
}

/// 未输入新密钥时决定是否沿用旧密钥：旧记录必须与当前地址绑定，否则拒绝——换了地址的请求不会带上旧密钥。
/// 只有两行的记录来自不含看图标志的旧格式，同样不沿用
fn resolve_token<'a>(key: Option<&'a str>, old: Option<&'a str>, url: &str) -> AppResult<&'a str> {
    Ok(match (key, old) {
        (Some(k), _) => k.trim(),
        (None, Some(s)) if s.starts_with("nm2:") && s.lines().count() == 2 => "",
        (None, Some(s)) => unpack(s, url)?.1,
        _ => "",
    })
}

pub fn save(account: &str, url: &str, vlm: bool, key: Option<&str>) -> AppResult<()> {
    let old = if key.is_none() { credentials::read_record(account)? } else { None };
    let token = resolve_token(key, old.as_deref(), url)?;
    if token.chars().any(char::is_control) { return Err(untrusted()); }
    credentials::set_secret(account, &format!("{}\n{}\n{}", binding(url)?, u8::from(vlm), token))
}

fn authorize(record: Option<&str>, url: &str, vlm: bool, allow_unbound: bool) -> AppResult<Option<String>> {
    canonical(url)?;
    let Some(record) = record else {
        return if allow_unbound { Ok(None) } else { Err(untrusted()) };
    };
    let (approved, token) = unpack(record, url)?;
    if vlm && !approved { return Err(untrusted()); }
    Ok((!token.is_empty()).then(|| token.to_owned()))
}

pub fn provider(id: &str, url: &str, vlm: bool) -> AppResult<Option<String>> {
    let builtin = matches!((id, canonical(url)?.trim_end_matches('/')),
        ("ollama-local", "http://127.0.0.1:11434/v1") |
        ("sakura-local", "http://127.0.0.1:8080/v1"));
    let record = credentials::read_record(&credentials::provider_account(id))?;
    authorize(record.as_deref(), url, vlm, builtin)
}

pub fn plugin(account: &str, url: &str) -> AppResult<Option<String>> {
    let loopback = Url::parse(url.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| matches!(h, "127.0.0.1" | "localhost" | "::1" | "[::1]")))
        .unwrap_or(false);
    authorize(credentials::read_record(account)?.as_deref(), url, false, loopback)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_and_image_permission_are_bound_outside_sqlite() {
        let url = "https://example.org/v1";
        let rec = format!("{}\n0\nsynthetic", binding(url).unwrap());
        assert_eq!(authorize(Some(&rec),url,false,false).unwrap().as_deref(),Some("synthetic"));
        assert!(authorize(Some(&rec),url,true,false).is_err());
        for other in ["https://example.net/v1","http://example.org/v1","https://example.org/other"] {
            assert!(authorize(Some(&rec),other,false,true).is_err());
        }
        assert!(authorize(Some("legacy"),url,false,true).is_err());
        assert!(authorize(None,url,true,false).is_err());
        assert!(authorize(None,url,false,false).is_err());
        assert!(plugin("missing-non-loopback-account", "https://remote.example.org/upscale").is_err());
        for bad in ["https://user:secret@example.org","https://example.org/?key=value","file:///a"] {
            assert!(canonical(bad).is_err());
        }
    }

    /// 保存时留空密钥只在「地址没变」的情况下沿用旧密钥；换地址、旧格式或未绑定地址的记录都不沿用
    #[test]
    fn blank_key_keeps_old_secret_only_for_the_same_endpoint() {
        let (a, b) = ("https://example.org/v1", "https://example.net/v1");
        let bound = format!("{}\n0\nsynthetic", binding(a).unwrap());
        assert_eq!(resolve_token(None, Some(&bound), a).unwrap(), "synthetic");
        assert!(resolve_token(None, Some(&bound), b).is_err(), "换了地址不得把旧密钥发给新端点");
        assert_eq!(resolve_token(None, Some("nm2:abc\nsynthetic"), a).unwrap(), "", "不含看图标志的旧格式不沿用");
        assert!(resolve_token(None, Some("legacy"), a).is_err());
        assert_eq!(resolve_token(None, None, a).unwrap(), "");
        assert_eq!(resolve_token(Some("  new  "), Some(&bound), b).unwrap(), "new", "显式输入优先");
    }
}
