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

/// 创建自定义缓存目录并清理其中遗留的 `basalt-vision-*` 子目录。
pub(crate) fn prepare_cache_dir(dir: &std::path::Path) -> Result<(), String> {
    if !dir.is_absolute() || dir.parent().is_none() {
        return Err("模型服务缓存目录必须是绝对路径且不能为盘符根目录".into());
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("无法创建模型服务缓存目录 {}: {e}", dir.display()))?;
    let mut cleaned = 0usize;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("basalt-vision-")
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && std::fs::remove_dir_all(entry.path()).is_ok()
            {
                cleaned += 1;
            }
        }
    }
    if cleaned > 0 {
        crate::logging::log_info(
            "llm_launcher",
            "cleanup_cache",
            &format!("已清理 {cleaned} 个旧 basalt-vision 缓存目录"),
        );
    }
    Ok(())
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
    let cache_dir = settings
        .get("llm.cache_dir")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from);
    let origin = reqwest::Url::parse(&cfg.base_url)
        .map_err(|_| AppError::Validation("本机服务地址无效".into()))?
        .origin()
        .ascii_serialization();
    match ensure_running(&origin, Some(cmd), cache_dir.as_deref()).await {
        SpawnOutcome::Failed(reason) => Err(AppError::Channel(format!("本机翻译服务启动失败：{reason}"))),
        SpawnOutcome::SpawnedButUnreachable => Err(AppError::Channel(format!(
            "已执行启动命令，90 秒内未能连接 {origin}，请检查端口、模型文件和显存"
        ))),
        SpawnOutcome::RefusedRemote => Err(AppError::Validation("仅回环地址可自动启动".into())),
        _ => Ok(()),
    }
}
