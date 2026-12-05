use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use tokio::sync::{Mutex, MutexGuard};

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::ExportManager;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbManager>,
    pub model_registry: Arc<RwLock<Vec<ModelPluginInfo>>>,
    pub engine_hub: Arc<EngineHub>,
    pub pipeline_cancel: Arc<AtomicBool>,
    pub pipeline_lock: Arc<Mutex<()>>,
    pub pipeline_lock_holder: Arc<RwLock<Option<&'static str>>>,
    pub export_manager: Arc<ExportManager>,
}

pub struct PipelineLockGuard<'a> {
    _guard: MutexGuard<'a, ()>,
    holder: &'a RwLock<Option<&'static str>>,
}

impl Drop for PipelineLockGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut w) = self.holder.write() {
            *w = None;
        }
    }
}

impl AppState {
    /// 非阻塞获取全局并发锁并登记持锁者，避免把单框重译/导出误报成「流水线运行中」
    pub fn try_acquire_lock(&self, label: &'static str, action: &str) -> AppResult<PipelineLockGuard<'_>> {
        let guard = self.pipeline_lock.try_lock().map_err(|_| {
            let cur = self
                .pipeline_lock_holder
                .read()
                .ok()
                .and_then(|g| *g)
                .unwrap_or("后台任务");
            AppError::Validation(format!("当前正在执行「{cur}」，请等待完成后再{action}"))
        })?;
        if let Ok(mut w) = self.pipeline_lock_holder.write() {
            *w = Some(label);
        }
        Ok(PipelineLockGuard {
            _guard: guard,
            holder: &self.pipeline_lock_holder,
        })
    }
}

/// 引用计数会话及在途任务全部退出后才释放，取消不会让下一任务与旧任务重叠。
pub(crate) struct ExportLease {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    holder: Arc<RwLock<Option<&'static str>>>,
}

impl Drop for ExportLease {
    fn drop(&mut self) {
        *self.holder.write().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl AppState {
    pub(crate) fn acquire_export(&self) -> AppResult<ExportLease> {
        let lock = self.pipeline_lock.clone().try_lock_owned()
            .map_err(|_| AppError::Validation("请等待当前任务或编辑完成后再导出".into()))?;
        let holder = self.pipeline_lock_holder.clone();
        *holder.write().unwrap_or_else(|e| e.into_inner()) = Some("导出");
        Ok(ExportLease { _lock: lock, holder })
    }
}
