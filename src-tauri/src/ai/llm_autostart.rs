//! 所有本机翻译入口共用供应商绑定的按需启动逻辑。
use super::llm_launcher::{ensure_running, SpawnOutcome};
use super::translate::LlmEndpointConfig;
use crate::error::{AppError, AppResult};

pub async fn run_with_auto_spawn<T, F, Fut>(
    db: Option<&crate::db::DbManager>,
    cfg: &LlmEndpointConfig,
    send: F,
) -> AppResult<T>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = AppResult<T>>,
{
    let Some(db) = db else { return send().await };
    prepare(db, cfg).await?;
    match send().await {
        Err(AppError::Channel(msg)) if msg.contains("连接失败") && crate::security::endpoint::is_loopback_url(&cfg.base_url) => {
            prepare(db, cfg).await?;
            send().await
        }
        other => other,
    }
}

/// 测试与翻译只使用当前供应商保存的回环启动命令，避免同端口预设串用。
pub async fn prepare(
    db: &crate::db::DbManager,
    cfg: &super::translate::LlmEndpointConfig,
) -> crate::error::AppResult<()> {
    let Some(id) = cfg.provider_id.as_deref() else {
        return Ok(());
    };
    if !crate::security::endpoint::is_loopback_url(&cfg.base_url) {
        return Ok(());
    }
    let settings = crate::db::repo_settings::get_all_settings(db)?;
    let command = settings
        .get("translation.providers")
        .and_then(|v| v.as_array())
        .and_then(|providers| {
            providers.iter().find(|p| {
                p["provider_id"] == id && p["base_url"].as_str().is_some_and(|url| url.trim() == cfg.base_url)
            })
        })
        .and_then(|p| p["launch_command"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(cmd) = command else { return Ok(()) };
    let origin = reqwest::Url::parse(&cfg.base_url)
        .map_err(|_| AppError::Validation("本机服务地址无效".into()))?
        .origin()
        .ascii_serialization();
    match ensure_running(&origin, Some(cmd)).await {
        SpawnOutcome::Failed(reason) => Err(AppError::Channel(format!("本机翻译服务启动失败：{reason}"))),
        SpawnOutcome::SpawnedButUnreachable => Err(AppError::Channel(format!(
            "已执行启动命令，90 秒内未能连接 {origin}，请检查端口、模型文件和显存"
        ))),
        SpawnOutcome::RefusedRemote => Err(AppError::Validation("仅回环地址可自动启动".into())),
        _ => Ok(()),
    }
}
