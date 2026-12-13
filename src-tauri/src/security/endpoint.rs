//! 授权和密钥作为同一个凭据原子保存。备份只能携带地址，不能改变本机授权。
use std::error::Error as _;
use std::time::Duration;

use reqwest::{Client, Url};
use sha2::{Digest, Sha256};
use crate::error::{AppError, AppResult};
use super::credentials::{self, sanitize_remote_error};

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

pub fn is_loopback_url(raw: &str) -> bool {
    Url::parse(raw.trim())
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| {
                matches!(
                    h.to_ascii_lowercase().as_str(),
                    "127.0.0.1" | "localhost" | "::1" | "[::1]"
                )
            })
        })
        .unwrap_or(false)
}

pub fn client() -> AppResult<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| AppError::Validation("无法初始化 HTTP 客户端".into()))
}

/// 为指定 URL 构造 HTTP 客户端：本机回环地址强制直连（.no_proxy()），绕过系统代理/Clash 劫持
pub fn client_for_url(url: &str) -> AppResult<Client> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none());
    if is_loopback_url(url) {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|_| AppError::Validation("无法初始化 HTTP 客户端".into()))
}

/// 收集 reqwest::Error 完整底层原因链并脱敏（用于结构化日志与界面可读诊断）
pub fn reqwest_error_cause_chain(err: &reqwest::Error, secrets: &[&str]) -> String {
    let mut top = err.to_string();
    if let Some(u) = err.url() {
        top = top.replace(u.as_str(), "<url>");
    }
    let mut parts = vec![top];
    let mut cur = err.source();
    let mut depth = 0usize;
    while let Some(src) = cur {
        if depth >= 6 {
            break;
        }
        let s = src.to_string();
        if !parts.iter().any(|p| p == &s) {
            parts.push(s);
        }
        cur = src.source();
        depth += 1;
    }
    sanitize_remote_error(&parts.join(" -> "), secrets)
}

/// 将 reqwest 连接/超时/传输异常转化为面向用户的中文诊断文本
pub fn describe_reqwest_error(err: &reqwest::Error, base_url: &str, secrets: &[&str]) -> String {
    let chain = reqwest_error_cause_chain(err, secrets);
    let lower = chain.to_ascii_lowercase();
    let origin = Url::parse(base_url.trim())
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_else(|_| base_url.trim().to_string());
    let loopback = is_loopback_url(base_url);

    if err.is_timeout() || lower.contains("timed out") {
        return format!("请求超时（{origin} 未在规定时间内响应，可在设置中调大翻译超时或等待本地模型冷启动）[{chain}]");
    }
    if lower.contains("refused") || lower.contains("os error 10061") {
        return if loopback {
            format!("无法连接到本机服务 {origin}（连接被拒绝，请确认 Basalt/Ollama/llama-server 已启动且端口一致）")
        } else {
            format!("无法连接到 {origin}（目标拒绝连接，请检查接口地址与端口）")
        };
    }
    if lower.contains("reset") || lower.contains("closed") || lower.contains("eof") || lower.contains("broken pipe") {
        return format!("与 {origin} 的连接被服务端中断（若使用图文翻译而模型未加载视觉权重，请改用文字或检查显存）[{chain}]");
    }
    if err.is_connect() {
        return if loopback {
            format!("连接本机服务 {origin} 失败（已禁用代理直连，请确认推理服务运行状态）[{chain}]")
        } else {
            format!("连接 {origin} 失败（请检查网络、代理设置或 TLS 证书）[{chain}]")
        };
    }
    format!("请求失败（{origin}）：{chain}")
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

#[cfg(test)]
tokio::task_local! {
    pub(crate) static TEST_APPROVAL: std::sync::Arc<std::sync::atomic::AtomicBool>;
}

pub fn provider(id: &str, url: &str, vlm: bool) -> AppResult<Option<String>> {
    let builtin = matches!((id, canonical(url)?.trim_end_matches('/')),
        ("ollama-local", "http://127.0.0.1:11434/v1") |
        ("sakura-local", "http://127.0.0.1:8080/v1"));
    #[cfg(test)]
    if let Ok(approved)=TEST_APPROVAL.try_with(|flag|flag.load(std::sync::atomic::Ordering::Relaxed)) {
        let record=format!("{}\n{}\n",binding(url)?,u8::from(approved));
        return authorize(Some(&record),url,vlm,false);
    }
    let record = credentials::read_record(&credentials::provider_account(id))?;
    authorize(record.as_deref(), url, vlm, builtin)
}

/// 读凭据记录的函数：生产环境读系统凭据管理器；测试注入不触碰它的实现
pub type RecordReader = fn(&str) -> AppResult<Option<String>>;

/// 生产环境使用的读取函数（系统凭据管理器）
pub fn default_record_reader() -> RecordReader {
    credentials::read_record
}

pub fn plugin(account: &str, url: &str) -> AppResult<Option<String>> {
    plugin_with(default_record_reader(), account, url)
}

/// `plugin` 的可注入版本：凭据记录由 `read_record` 提供，其余判定相同
pub fn plugin_with(read_record: RecordReader, account: &str, url: &str) -> AppResult<Option<String>> {
    let loopback = Url::parse(url.trim())
        .ok()
        .and_then(|u| u.host_str().map(|h| matches!(h, "127.0.0.1" | "localhost" | "::1" | "[::1]")))
        .unwrap_or(false);
    authorize(read_record(account)?.as_deref(), url, false, loopback)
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
        // 凭据记录由测试提供，不读真实的凭据管理器
        fn no_record(_: &str) -> AppResult<Option<String>> { Ok(None) }
        assert!(plugin_with(no_record, "missing-non-loopback-account", "https://remote.example.org/upscale").is_err());
        assert_eq!(plugin_with(no_record, "any", "http://127.0.0.1:8080/upscale").unwrap(), None, "回环地址免信任确认");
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
