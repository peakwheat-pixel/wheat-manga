//! G16 审核修复回归（NM-089）：测试里的日志目录按线程隔离。
//! 切换日志目录只影响当前线程写出的日志，并行运行的其他测试线程不会把日志写进这个临时目录

use std::fs;
use std::sync::mpsc;

use serde_json::json;

use crate::logging::{log_error, set_logs_dir_for_test};

/// 另一个线程写出的日志不会落进本线程的日志目录；本线程自己的日志照常落盘
#[test]
fn log_dir_is_isolated_between_test_threads() {
    let dir = std::env::temp_dir().join(format!("nmv2-fix-g16-log-isolation-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let prev = set_logs_dir_for_test(Some(dir.clone()));

    let (done_tx, done_rx) = mpsc::channel::<()>();
    let spawned = std::thread::spawn(move || {
        log_error("isolation", "other_thread", "别的测试线程的日志", json!({}));
        let _ = done_tx.send(());
    });
    done_rx.recv().unwrap();
    spawned.join().unwrap();
    log_error("isolation", "this_thread", "本线程的日志", json!({}));

    let jsonl = fs::read_to_string(dir.join("errors.jsonl")).expect("本线程的日志应落盘");
    assert_eq!(jsonl.lines().count(), 1, "只应有本线程写的那一条: {jsonl}");
    assert!(jsonl.contains("本线程的日志"));
    assert!(!jsonl.contains("别的测试线程的日志"), "其他线程的日志不得写进本线程的日志目录");

    set_logs_dir_for_test(prev);
    let _ = fs::remove_dir_all(&dir);
}
