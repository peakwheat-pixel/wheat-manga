//! 记录本程序自己拉起的子进程，并在应用退出或闲置超时后结束它们。
//!
//! 只按自己记录的 PID 动手：同一个端口上是谁拉起的无法可靠区分，
//! 手动启动的实例不在记录里，因此不会被误杀。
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
    /// 最后一次活跃时间（拉起或成功翻译时刷新）
    last_active: Instant,
}

static SPAWNED_PIDS: Mutex<Vec<ChildRecord>> = Mutex::new(Vec::new());

/// 记下一个由本程序拉起的进程
pub(crate) fn record_child(origin: &str, pid: u32) {
    let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|c| c.pid != pid);
    guard.push(ChildRecord { origin: origin.to_string(), pid, last_active: Instant::now() });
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
        if kill_pid_tree(c.pid) {
            killed += 1;
        }
        logging::log_info(
            "llm_launcher",
            "idle_kill_child",
            &format!("闲置 {} 秒后结束本程序拉起的翻译服务进程 pid {}（{}）", max_idle.as_secs(), c.pid, c.origin),
        );
    }
    (killed, total)
}

/// 结束本程序自己拉起的全部子进程。返回 (结束的数量, 尝试的数量)。
///
/// Windows 上用 `taskkill /PID <pid> /T /F`：`/T` 连带结束派生的子进程
/// （`cmd /C` 包裹时真正跑起来的服务常是孙进程），`/F` 强制结束。
/// 参数全部来自本进程记录的数值 PID，不拼接任何外部字符串。
pub fn kill_spawned_children() -> (usize, usize) {
    let children: Vec<ChildRecord> = {
        let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    };
    let total = children.len();
    let mut killed = 0;
    for c in children {
        if kill_pid_tree(c.pid) {
            killed += 1;
        }
        logging::log_info(
            "llm_launcher",
            "exit_kill_child",
            &format!("退出时结束本程序拉起的翻译服务进程 pid {}（{}）", c.pid, c.origin),
        );
    }
    (killed, total)
}

#[cfg(target_os = "windows")]
fn kill_pid_tree(pid: u32) -> bool {
    Command::new("taskkill")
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
        assert!(is_idle_for_test(999_003, std::time::Duration::from_secs(300)), "应已闲置");
        // 成功翻译后刷新，重新变成活跃
        touch_origin("http://127.0.0.1:8080");
        assert!(!is_idle_for_test(999_003, std::time::Duration::from_secs(300)), "刷新后不应再算闲置");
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
        guard.iter().any(|c| c.pid == pid && c.last_active.elapsed() >= max_idle)
    }
}
