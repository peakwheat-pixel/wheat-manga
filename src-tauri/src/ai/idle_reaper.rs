use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use tokio::sync::Mutex;
use tokio::time::MissedTickBehavior;

use crate::ai::engine_hub::EngineHub;
use crate::ai::translate::is_local_loopback_endpoint;
use crate::db::{repo_settings, DbManager};

pub const DEFAULT_IDLE_RELEASE_SECS: u64 = 300;
pub const IDLE_CHECK_INTERVAL_SECS: u64 = 30;

/// 从数据库读取闲置自动释放阈值（0 表示关闭；其余有效值限制在 60..=3600 秒，默认 300 秒）
pub fn read_idle_release_secs(db: &DbManager) -> u64 {
    let Ok(settings) = repo_settings::get_all_settings(db) else {
        return DEFAULT_IDLE_RELEASE_SECS;
    };
    match settings.get("vram.idle_auto_release_secs").and_then(|v| v.as_u64()) {
        Some(0) => 0,
        Some(secs) => secs.clamp(60, 3600),
        None => DEFAULT_IDLE_RELEASE_SECS,
    }
}

/// 解析当前激活翻译供应商是否为本机回环地址，若是则返回其 origin（含 scheme/host/port）
pub fn resolve_active_loopback_origin(db: &DbManager) -> Option<String> {
    let settings = repo_settings::get_all_settings(db).ok()?;
    let active_id = settings
        .get("translation.active_provider_id")
        .and_then(|v| v.as_str())
        .unwrap_or("ollama-local");
    let providers = settings.get("translation.providers").and_then(|v| v.as_array())?;
    let base_url = providers
        .iter()
        .find(|p| p.get("provider_id").and_then(|v| v.as_str()) == Some(active_id))
        .and_then(|p| p.get("base_url").and_then(|v| v.as_str()))?;
    if !is_local_loopback_endpoint(base_url) {
        return None;
    }
    Url::parse(base_url.trim())
        .ok()
        .map(|u| u.origin().ascii_serialization())
}

/// 向本机回环推理服务发一次卸载探测（由 vram_reclaim 统一兼容 Basalt /v1/unload 与 Ollama keep_alive=0）
pub async fn probe_loopback_unload(origin: &str) {
    let _ = crate::ai::vram_reclaim::unload_loopback_llm(origin, None).await;
}

/// 单轮闲置检查与释放：先非阻塞尝试获取 pipeline_lock，同时检查视觉槽位和回环 LLM 活跃时间戳
pub async fn run_idle_release_tick(
    db: &Arc<DbManager>,
    engine_hub: &Arc<EngineHub>,
    pipeline_lock: &Arc<Mutex<()>>,
) -> bool {
    let db_r = db.clone();
    let Ok(secs) = tokio::task::spawn_blocking(move || read_idle_release_secs(&db_r)).await else {
        return false;
    };
    if secs == 0 {
        return false;
    }
    let max_idle = Duration::from_secs(secs);
    let (visual_released, mut expired_llms) = {
        let Ok(_guard) = pipeline_lock.try_lock() else {
            return false;
        };
        (
            engine_hub.release_if_idle(max_idle),
            crate::ai::vram_reclaim::take_expired_idle_llms(max_idle),
        )
    };
    if !visual_released && expired_llms.is_empty() {
        return false;
    }
    let db_o = db.clone();
    let fallback_target = tokio::task::spawn_blocking(move || {
        crate::ai::vram_reclaim::shrink_host_memory(Some(&db_o));
        if visual_released {
            crate::ai::vram_reclaim::resolve_loopback_target(&db_o, None)
        } else {
            None
        }
    })
    .await
    .ok()
    .flatten();
    if let Some((ori, model)) = fallback_target {
        if !expired_llms.iter().any(|(o, _)| o == &ori) {
            expired_llms.push((ori, model));
        }
    }
    for (origin, model) in expired_llms {
        let _ = crate::ai::vram_reclaim::unload_loopback_llm(&origin, model.as_deref()).await;
    }
    true
}

/// 在 Tauri 异步运行时启动每 30 秒执行一次的显存闲置自动释放后台循环（单进程无子进程）
pub fn spawn_idle_reaper(
    db: Arc<DbManager>,
    engine_hub: Arc<EngineHub>,
    pipeline_lock: Arc<Mutex<()>>,
) {
    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(IDLE_CHECK_INTERVAL_SECS));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let _ = run_idle_release_tick(&db, &engine_hub, &pipeline_lock).await;
        }
    });
}
