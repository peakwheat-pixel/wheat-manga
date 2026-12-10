//! 导出会话的空闲回收（NM-015）。
//! 会话在生存期内一直持有全局导出锁。界面被卸载或页面重载后既不会 finalize 也不会 cancel，
//! 没有回收的话此后流水线、精修保存、导入、删书都会被「当前正在执行『导出』」拒绝，直到重启应用

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::export::path_grant::PathGrants;
use crate::export::session::ExportManager;
use crate::export::session_state::{ExportSession, SessionEntry};

/// 会话连续空闲这么久（没有页面追加与文本快照，也没有在途封装）就视为已被遗弃
pub(crate) const EXPORT_SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

impl ExportManager {
    /// 空闲回收入口：由显存巡检线程调用，测试传入推进后的时刻
    pub(crate) fn reclaim_idle_sessions(&self, now: Instant) -> usize {
        reclaim_idle_sessions(&self.sessions, now, EXPORT_SESSION_IDLE_TIMEOUT)
    }

    pub(crate) fn path_grants(&self) -> &PathGrants {
        &self.path_grants
    }
}

/// 把空闲超过 `max_idle` 的会话移出会话表：导出锁随会话释放，暂存目录随会话清理。
/// 正在封装或有在途追加的会话不动，它们还会自己走到 finalize / cancel
fn reclaim_idle_sessions(
    sessions: &Mutex<HashMap<String, SessionEntry>>,
    now: Instant,
    max_idle: Duration,
) -> usize {
    let is_stale = |s: &ExportSession| !s.finalizing && s.in_flight_appends == 0 && now.saturating_duration_since(s.last_activity) > max_idle;
    let mut table = sessions.lock().unwrap_or_else(|e| e.into_inner());
    let stale: Vec<String> = table
        .iter()
        .filter(|(_, entry)| is_stale(&entry.0.lock().unwrap_or_else(|e| e.into_inner())))
        .map(|(sid, _)| sid.clone())
        .collect();
    for sid in &stale {
        if let Some(entry) = table.remove(sid) {
            abandon(entry);
            crate::logging::log_info(
                "export",
                "session_reclaimed",
                &format!("导出会话空闲超过 {} 分钟未结束，已回收并释放导出锁: {sid}", max_idle.as_secs() / 60),
            );
        }
    }
    stale.len()
}

/// 标记取消并清空页面快照。`entry` 的最后一个引用释放时，导出锁与暂存目录随之回收
fn abandon(entry: SessionEntry) {
    let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
    g.cancelled = true;
    g.pages.clear();
    g.pending_text.clear();
    entry.1.notify_all();
}
