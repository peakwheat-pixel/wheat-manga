//! 保存对话框选定的路径的授权令牌（NM-052）。
//! 对话框改由 Rust 弹出，选定的路径只登记在这里；前端拿到的只是随机令牌。
//! 这样即使前端被注入脚本，也调不到「向任意路径写文件」这个入口

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::export::types::ExportTarget;

/// 令牌有效期：够前端在选完路径后做完光栅化 / 汇总再写入
const GRANT_TTL: Duration = Duration::from_secs(10 * 60);
/// 表里最多同时留这么多令牌；正常使用一次只有一个，堆积说明前端在反复弹框
const MAX_GRANTS: usize = 64;

struct Grant {
    target: ExportTarget,
    expires: Instant,
}

#[derive(Default)]
pub struct PathGrants {
    inner: Mutex<HashMap<String, Grant>>,
}

impl PathGrants {
    /// 记录保存对话框选中的目标及其快照，并签发一次性令牌。
    pub(crate) fn issue_write(&self, path: PathBuf, now: Instant) -> AppResult<String> {
        self.issue_target(ExportTarget::capture(path)?, now)
    }

    pub(crate) fn issue_target(&self, target: ExportTarget, now: Instant) -> AppResult<String> {
        let token = Uuid::new_v4().to_string();
        let mut table = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        table.retain(|_, grant| grant.expires > now);
        if table.len() >= MAX_GRANTS {
            table.clear();
        }
        table.insert(token.clone(), Grant { target, expires: now + GRANT_TTL });
        Ok(token)
    }

    /// 用令牌换取目标及原始快照。令牌只能核销一次，且须在有效期内使用。
    pub(crate) fn take_write(&self, token: &str, now: Instant) -> AppResult<ExportTarget> {
        let mut table = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let grant = table
            .remove(token)
            .ok_or_else(|| AppError::Validation("导出路径令牌无效或已使用，请重新选择保存位置".into()))?;
        if grant.expires <= now {
            return Err(AppError::Validation("导出路径令牌已过期，请重新选择保存位置".into()));
        }
        Ok(grant.target)
    }
}
