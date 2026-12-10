//! 记录本程序自己拉起的子进程，并在应用退出时结束它们。
//!
//! 只按自己记录的 PID 动手：同一个端口上是谁拉起的无法可靠区分，
//! 手动启动的实例不在记录里，因此不会被误杀。

use std::process::{Command, Stdio};
use std::sync::Mutex;

use crate::logging;

/// (来源 origin, 进程号)
static SPAWNED_PIDS: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

/// 记下一个由本程序拉起的进程
pub(crate) fn record_child(origin: &str, pid: u32) {
    let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(_, p)| *p != pid);
    guard.push((origin.to_string(), pid));
}

/// 是否有由本程序拉起、尚未结束的进程
pub fn has_spawned_children() -> bool {
    !SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// 结束本程序自己拉起的全部子进程。返回 (结束的数量, 尝试的数量)。
///
/// Windows 上用 `taskkill /PID <pid> /T /F`：`/T` 连带结束派生的子进程
/// （`cmd /C` 包裹时真正跑起来的服务常是孙进程），`/F` 强制结束。
/// 参数全部来自本进程记录的数值 PID，不拼接任何外部字符串。
pub fn kill_spawned_children() -> (usize, usize) {
    let children: Vec<(String, u32)> = {
        let mut guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    };
    let total = children.len();
    let mut killed = 0;
    for (origin, pid) in children {
        if kill_pid_tree(pid) {
            killed += 1;
        }
        logging::log_info(
            "llm_launcher",
            "exit_kill_child",
            &format!("退出时结束本程序拉起的翻译服务进程 pid {pid}（{origin}）"),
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

    #[test]
    fn recorded_children_are_drained_once() {
        // 同一个 pid 重复记录只保留一条
        record_child("http://127.0.0.1:8080", 999_001);
        record_child("http://127.0.0.1:8080", 999_001);
        {
            let guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(guard.iter().filter(|(_, p)| *p == 999_001).count(), 1);
        }
        // 掏空后不再残留，避免同一批 PID 被结束两次
        let _ = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect::<Vec<_>>();
        let guard = SPAWNED_PIDS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.is_empty());
    }
}
