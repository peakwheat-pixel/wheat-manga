use crate::ai::registry::ModelPluginInfo;
use crate::error::{AppError, AppResult};
use crate::security::{credentials, endpoint};
use serde::Serialize;

#[derive(Serialize)]
pub struct ScannedModel {
    #[serde(flatten)]
    model: ModelPluginInfo,
    authorized: bool,
}

pub(super) fn authorized(m: &ModelPluginInfo) -> bool {
    if m.backend != "http_plugin" { return true; }
    let Some(url) = m.defaults.as_ref().and_then(|d| d.get("endpoint")?.as_str()) else { return false };
    endpoint::plugin(&credentials::http_plugin_account_scoped(&m.task, &m.id), url).is_ok()
}

pub(super) fn scanned(model: ModelPluginInfo) -> ScannedModel {
    ScannedModel { authorized: authorized(&model), model }
}

fn validate(url: &str, expected: &str, token: &str, without_key: bool) -> AppResult<()> {
    if endpoint::canonical(url)? != endpoint::canonical(expected)? {
        return Err(AppError::Validation("插件地址已变化，请重新扫描并核对接收方".into()));
    }
    if token.trim().is_empty() != without_key {
        return Err(AppError::Validation("请输入 Token 或明确确认无密钥授权".into()));
    }
    Ok(())
}

pub(super) fn save(task: &str, id: &str, url: &str, expected: &str, key: &str, without_key: bool) -> AppResult<()> {
    validate(url, expected, key, without_key)?;
    let account = credentials::http_plugin_account_scoped(task, id);
    if without_key && credentials::read_record(&account)?.is_some() {
        return Err(AppError::Validation("此插件已有授权记录，请先确认清除后再授权".into()));
    }
    // 仅写入与该地址绑定的空令牌记录。发送请求仍须逐次通过原有端点验证。
    endpoint::save(&account, url, false, Some(key))
}

#[test]
fn keyless_requires_explicit_approval_for_same_endpoint() {
    let url = "https://example.invalid/plugin";
    assert!(validate(url, url, "", false).is_err());
    assert!(validate(url, url, "", true).is_ok());
    assert!(validate(url, "https://example.invalid/other", "", true).is_err());
    assert!(validate(url, url, "fixture", true).is_err());
    assert!(validate(url, url, "fixture", false).is_ok());
}
