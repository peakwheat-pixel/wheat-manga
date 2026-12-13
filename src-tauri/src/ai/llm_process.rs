//! 记录本程序自己拉起的子进程，并在应用退出或闲置超时后结束它们。
//!
//! 持有进程句柄并跟踪 Windows 作业对象，避免 PID 复用误伤手动启动的程序。
//!
//! 每条记录带一个「最后活跃时间」：拉起时置为当前时间，之后每次成功翻译都会刷新
//! （`touch_origin`）。闲置结束进程时按它判断，避免「刚拉起就被杀」或
//! 「翻译失败导致从未记录活跃时间、永远不回收」两种极端。

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use crate::logging;

/// 一个由本程序拉起的进程
struct ChildRecord {
    origin: String,
    pid: u32,
    child: Option<std::process::Child>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
    /// 最后一次活跃时间（拉起或成功翻译时刷新）
    last_active: Instant,
}

static SPAWNED_PIDS: Mutex<Vec<ChildRecord>> = Mutex::new(Vec::new());

impl ChildRecord {
    fn stop(mut self) -> bool {
        #[cfg(windows)]
        if let Some(job) = self.job.take() {
            use std::os::windows::io::AsRawHandle;
            if unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(job.as_raw_handle(), 0) } != 0 {
                return true;
            }
        }
        // 无法创建作业时，只有原始句柄仍存活才允许按 PID 清理进程树。
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)) && kill_pid_tree(child.id()))
    }
}

pub(super) fn track(
    origin: &str,
    child: std::process::Child,
    #[cfg(windows)] job: Option<std::os::windows::io::OwnedHandle>,
) {
    let record = ChildRecord {
        origin: origin.into(),
        pid: child.id(),
        child: Some(child),
        #[cfg(windows)]
        job,
        last_active: Instant::now(),
    };
    SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).push(record);
}

#[cfg(test)]
fn record_child(origin: &str, pid: u32) {
    let mut guard = SPAWNED_PIDS.lock().unwrap();
    guard.retain(|c| c.pid != pid);
    guard.push(ChildRecord {
        origin: origin.into(),
        pid,
        child: None,
        #[cfg(windows)]
        job: None,
        last_active: Instant::now(),
    });
}

/// 刷新某个来源的活跃时间：翻译请求成功后调用
pub(crate) fn touch_origin(origin: &str) {
    let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
    for c in guard.iter_mut().filter(|c| c.origin == origin) {
        c.last_active = Instant::now();
    }
}

/// 是否有由本程序拉起、尚未结束的进程
pub fn has_spawned_children() -> bool {
    !SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// 结束闲置超过 `max_idle` 的、由本程序拉起的进程。返回 (结束数量, 检查数量)。
///
/// 刚拉起或刚翻译过的不会被结束；只有一直没动静的才回收。
pub fn kill_idle_children(max_idle: std::time::Duration) -> (usize, usize) {
    let expired: Vec<ChildRecord> = {
        let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        let (due, keep): (Vec<_>, Vec<_>) = guard.drain(..).partition(|c| c.last_active.elapsed() >= max_idle);
        *guard = keep;
        due
    };
    let total = expired.len();
    let mut killed = 0;
    for c in expired {
        let label = format!("{} pid {}", c.origin, c.pid);
        let stopped = c.stop();
        if stopped {
            killed += 1;
        }
        logging::log_info(
            "llm_launcher",
            "stop_owned",
            &format!("{label} 结束服务进程树结果 {stopped}"),
        );
    }
    (killed, total)
}

/// 结束本程序自己拉起的全部子进程。返回 (结束的数量, 尝试的数量)。
///
/// Windows 优先使用独立作业对象，无法建立作业时才对持有句柄的存活进程使用 taskkill。
pub fn kill_spawned_children() -> (usize, usize) {
    let children: Vec<ChildRecord> = {
        let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    };
    let total = children.len();
    let mut killed = 0;
    for c in children {
        let label = format!("{} pid {}", c.origin, c.pid);
        let stopped = c.stop();
        if stopped {
            killed += 1;
        }
        logging::log_info(
            "llm_launcher",
            "stop_owned",
            &format!("{label} 结束服务进程树结果 {stopped}"),
        );
    }
    (killed, total)
}

#[cfg(target_os = "windows")]
fn kill_pid_tree(pid: u32) -> bool {
    use std::os::windows::process::CommandExt;
    Command::new("taskkill")
        .creation_flags(0x08000000)
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
fn kill_pid_tree(pid: u32) -> bool {
    Command::new("kill")
        .args(["-9", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 这几个用例共用同一个全局表（`SPAWNED_PIDS`），并行跑会互相清空。
    /// 用一把测试内的锁把它们串行化；断言行为不变
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock_tests() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn recorded_children_are_drained_once() {
        let _guard = lock_tests();
        clear_for_test();
        // 同一个 pid 重复记录只保留一条
        record_child("http://127.0.0.1:8080", 999_001);
        record_child("http://127.0.0.1:8080", 999_001);
        assert_eq!(count_for_test(), 1);
        // 掏空后不再残留，避免同一批 PID 被结束两次
        clear_for_test();
        assert_eq!(count_for_test(), 0);
    }

    #[test]
    fn fresh_child_is_not_treated_as_idle() {
        let _guard = lock_tests();
        clear_for_test();
        record_child("http://127.0.0.1:8080", 999_002);
        // 刚拉起（或刚刷新过活跃时间）的进程不应被判为闲置
        let (killed, total) = kill_idle_children(std::time::Duration::from_secs(300));
        assert_eq!((killed, total), (0, 0), "刚拉起的进程不能被杀");
        assert_eq!(count_for_test(), 1, "记录应保留");
        clear_for_test();
    }

    #[test]
    fn touch_keeps_a_child_alive() {
        let _guard = lock_tests();
        clear_for_test();
        record_child("http://127.0.0.1:8080", 999_003);
        // 把最后活跃时间推到很久以前，模拟闲置
        set_last_active_for_test(999_003, std::time::Duration::from_secs(600));
        assert!(
            is_idle_for_test(999_003, std::time::Duration::from_secs(300)),
            "应已闲置"
        );
        // 成功翻译后刷新，重新变成活跃
        touch_origin("http://127.0.0.1:8080");
        assert!(
            !is_idle_for_test(999_003, std::time::Duration::from_secs(300)),
            "刷新后不应再算闲置"
        );
        clear_for_test();
    }

    #[cfg(test)]
    fn count_for_test() -> usize {
        SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    #[cfg(test)]
    fn clear_for_test() {
        SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    #[cfg(test)]
    fn set_last_active_for_test(pid: u32, ago: std::time::Duration) {
        let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        for c in guard.iter_mut().filter(|c| c.pid == pid) {
            c.last_active = Instant::now() - ago;
        }
    }

    #[cfg(test)]
    fn is_idle_for_test(pid: u32, max_idle: std::time::Duration) -> bool {
        let guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .iter()
            .any(|c| c.pid == pid && c.last_active.elapsed() >= max_idle)
    }
}
