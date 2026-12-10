//! 按 `base_url` 查供应商的启动命令，并包装「先检查、失败再拉起重试一次」的请求流程。
//! 进程拉起与端口探测在 `llm_launcher`；这里只负责把两者按翻译路径的需要串起来。

use serde_json::json;

use crate::logging;

use super::llm_launcher::{ensure_running, SpawnOutcome};

/// 按 `base_url` 从库里查出该供应商配置的启动命令。
/// 找不到配置或没配命令都返回 `None`（不自动拉起）。用 origin 比对而不是完整 URL，
/// 免得 `/v1` 结尾写不写导致匹配不上。
pub fn launch_command_for(db: &crate::db::DbManager, base_url: &str) -> Option<String> {
    let origin = reqwest::Url::parse(base_url).ok()?.origin().ascii_serialization();
    let settings = crate::db::repo_settings::get_all_settings(db).ok()?;
    let providers = settings.get("translation.providers")?.as_array()?;
    providers.iter().find_map(|p| {
        let url = p.get("base_url")?.as_str()?;
        let p_origin = reqwest::Url::parse(url).ok()?.origin().ascii_serialization();
        if p_origin != origin {
            return None;
        }
        p.get("launch_command")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    })
}

/// 「先检查、失败再拉起重试一次」的通用包装：`send` 负责真正发请求。
///
/// 1. 发请求前若该地址配置了启动命令且端口未监听，先拉起并等就绪；
/// 2. 请求仍因「连接失败」而失败时，再拉起一次并重试，覆盖「检查之后服务才被杀掉」的窗口。
///
/// `db` 为 `None` 时只发一次请求，行为与不带拉起的旧路径完全一致。
pub async fn run_with_auto_spawn<T, F, Fut>(
    db: Option<&crate::db::DbManager>,
    base_url: &str,
    send: F,
) -> crate::error::AppResult<T>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = crate::error::AppResult<T>>,
{
    let Some(db) = db else {
        return send().await;
    };
    let command = launch_command_for(db, base_url);
    let origin = reqwest::Url::parse(base_url).ok().map(|u| u.origin().ascii_serialization());
    if let (Some(cmd), Some(origin)) = (command.as_deref(), origin.as_deref()) {
        // 已在监听时 ensure_running 只做一次 TCP 探测，代价可忽略
        if let SpawnOutcome::Failed(reason) = ensure_running(origin, Some(cmd)).await {
            logging::log_error(
                "llm_launcher",
                "before_request",
                &format!("翻译前拉起本机服务失败: {reason}"),
                json!({ "origin": origin }),
            );
        }
    }
    match send().await {
        Ok(v) => Ok(v),
        Err(err) if is_connect_error(&err) && command.is_some() => {
            let Some(origin) = origin else { return Err(err) };
            let outcome = ensure_running(&origin, command.as_deref()).await;
            if !outcome.can_proceed() {
                return Err(err);
            }
            logging::log_info("llm_launcher", "retry_after_spawn", "连接失败后已拉起本机服务，重试一次翻译请求");
            send().await
        }
        Err(err) => Err(err),
    }
}

fn is_connect_error(err: &crate::error::AppError) -> bool {
    matches!(err, crate::error::AppError::Channel(msg) if msg.contains("连接失败"))
}
