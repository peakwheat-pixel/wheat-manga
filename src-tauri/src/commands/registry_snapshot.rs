//! 模型清单快照的共享入口（N38）。`commands/pipeline.rs` 与 `commands/export.rs` 都从这里取，
//! 避免两处各自实现一份「空清单就扫描」的逻辑

use tauri::async_runtime::spawn_blocking;
use tokio::sync::Mutex;

use crate::ai::registry::{scan_models_dir, ModelPluginInfo};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// 兜底扫描的进程级串行锁：两个命令同时遇到空清单时只让第一个去扫描，
/// 第二个等它写完回注册表后直接读结果，不必再读一遍所有权重做 SHA-256
static SCAN_LOCK: Mutex<()> = Mutex::const_new(());

/// 取模型清单快照；后台扫描尚未完成时兜底按需扫描一次，确保启动后立即可用。
/// 扫描要读完所有权重做 SHA-256（几个 GB、数秒），放进阻塞线程池，不占异步运行时线程
pub(crate) async fn snapshot_registry(state: &AppState) -> AppResult<Vec<ModelPluginInfo>> {
    if let Some(cur) = read_registry(state)? {
        return Ok(cur);
    }
    // 拿不到锁说明另一个命令正在扫描：等它扫完、写完注册表，再读一次就能拿到结果
    let _guard = SCAN_LOCK.lock().await;
    if let Some(cur) = read_registry(state)? {
        return Ok(cur);
    }
    let models_dir = state.db.paths().models_dir.clone();
    let scanned = spawn_blocking(move || scan_models_dir(&models_dir))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    if let Ok(mut w) = state.model_registry.write() {
        *w = scanned.clone();
    }
    Ok(scanned)
}

/// 读当前注册表；锁异常报错，空清单返回 `None`
fn read_registry(state: &AppState) -> AppResult<Option<Vec<ModelPluginInfo>>> {
    let cur = state
        .model_registry
        .read()
        .map(|g| g.clone())
        .map_err(|_| AppError::Channel("模型注册表锁异常".to_string()))?;
    Ok((!cur.is_empty()).then_some(cur))
}
