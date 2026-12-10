#[cfg(test)]
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

use chrono::Utc;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult};

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
const MAX_FIELD_CHARS: usize = 2000;

static LOG_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static LOG_IO_LOCK: Mutex<()> = Mutex::new(());
static PANIC_HOOK_ONCE: Once = Once::new();

fn log_dir_slot() -> &'static Mutex<Option<PathBuf>> {
    LOG_DIR.get_or_init(|| Mutex::new(None))
}

#[cfg(test)]
thread_local! {
    /// 测试线程自己的日志目录。只影响本线程写出的日志：并行运行的其他测试线程照旧不落盘，
    /// 不会把日志写进这里，这里读到的也只有自己的
    static TEST_LOG_DIR: RefCell<Option<PathBuf>> = RefCell::new(None);
}

fn current_logs_dir() -> Option<PathBuf> {
    #[cfg(test)]
    { TEST_LOG_DIR.with(|dir| dir.borrow().clone()) }
    #[cfg(not(test))]
    { log_dir_slot().lock().unwrap_or_else(|e| e.into_inner()).clone() }
}

/// 初始化日志目录并挂载全局 panic 捕获钩子
pub fn init(logs_dir: PathBuf) {
    let _ = fs::create_dir_all(&logs_dir);
    *log_dir_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(logs_dir);

    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            log_error(
                "runtime",
                "panic",
                &payload,
                json!({ "thread": thread, "location": location }),
            );
            prev(info);
        }));
    });
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...(truncated)")
    } else {
        head
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("api_key")
        || k.contains("apikey")
        || k.contains("secret")
        || k.contains("token")
        || k.contains("authorization")
        || k.contains("password")
}

fn sanitize_json_value(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(truncate_chars(&s, MAX_FIELD_CHARS)),
        Value::Array(arr) => Value::Array(arr.into_iter().map(sanitize_json_value).collect()),
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, val) in map {
                if is_sensitive_key(&k) {
                    out.insert(k, Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k, sanitize_json_value(val));
                }
            }
            Value::Object(out)
        }
        other => other,
    }
}

fn append_line_with_limit(path: &Path, prev_path: &Path, line: &str, max_bytes: u64) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let next_len = line.len() as u64 + 1;
    if let Ok(meta) = fs::metadata(path) {
        if meta.len().saturating_add(next_len) > max_bytes {
            let _ = fs::remove_file(prev_path);
            let _ = fs::rename(path, prev_path);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

/// 写入一条一般运行信息到 app.log
pub fn log_info(module: &str, stage: &str, message: &str) {
    let Some(dir) = current_logs_dir() else {
        return;
    };
    let ts = Utc::now().to_rfc3339();
    let safe_msg = truncate_chars(message, MAX_FIELD_CHARS).replace(['\r', '\n'], " ");
    let line = format!("[{ts}] [INFO] [{module}/{stage}] {safe_msg}");
    let _guard = LOG_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_line_with_limit(&dir.join("app.log"), &dir.join("app.prev.log"), &line, MAX_LOG_BYTES);
}

/// 写入脱敏后的结构化错误日志（同时写 errors.jsonl、app.log 与 stderr）
pub fn log_error(module: &str, stage: &str, message: &str, context: Value) {
    eprintln!("[error][{module}/{stage}] {message}");
    let Some(dir) = current_logs_dir() else {
        return;
    };
    let ts = Utc::now().to_rfc3339();
    let safe_msg = truncate_chars(message, MAX_FIELD_CHARS);
    let safe_ctx = sanitize_json_value(context);
    let record = json!({
        "ts": ts,
        "version": env!("CARGO_PKG_VERSION"),
        "level": "ERROR",
        "module": module,
        "stage": stage,
        "message": safe_msg,
        "context": safe_ctx,
    });
    let json_line = record.to_string();
    let app_line = format!(
        "[{}] [ERROR] [{}/{}] {}",
        ts,
        module,
        stage,
        safe_msg.replace(['\r', '\n'], " ")
    );
    let _guard = LOG_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_line_with_limit(&dir.join("errors.jsonl"), &dir.join("errors.prev.jsonl"), &json_line, MAX_LOG_BYTES);
    append_line_with_limit(&dir.join("app.log"), &dir.join("app.prev.log"), &app_line, MAX_LOG_BYTES);
}

fn collect_non_empty_lines(path: &Path, out: &mut Vec<String>) -> AppResult<()> {
    match fs::read_to_string(path) {
        Ok(content) => {
            for line in content.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(AppError::Io(e)),
    }
}

/// 读取最近 N 条错误 JSONL 日志（跨 prev/主文件合并后取末尾记录）
pub fn read_recent_error_logs(logs_dir: &Path, limit: usize) -> AppResult<String> {
    let max_lines = limit.clamp(1, 500);
    let _guard = LOG_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut lines = Vec::new();
    collect_non_empty_lines(&logs_dir.join("errors.prev.jsonl"), &mut lines)?;
    collect_non_empty_lines(&logs_dir.join("errors.jsonl"), &mut lines)?;
    if lines.is_empty() {
        return Ok(String::new());
    }
    let start = lines.len().saturating_sub(max_lines);
    Ok(lines[start..].join("\n"))
}

/// 清空全部持久化日志文件
pub fn clear_logs(logs_dir: &Path) -> AppResult<()> {
    let _guard = LOG_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for name in ["errors.jsonl", "errors.prev.jsonl", "app.log", "app.prev.log"] {
        match fs::remove_file(logs_dir.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AppError::Io(e)),
        }
    }
    Ok(())
}

/// 把当前线程的日志目录切到 `dir`，返回本线程原先的目录（调用方负责恢复）。
/// 只作用于当前线程：进程级的全局目录不动，并行运行的其他测试线程不会把日志写进这个临时目录，
/// 它收尾删除目录之后也不会被迟到的写入重建出来
#[cfg(test)]
pub(crate) fn set_logs_dir_for_test(dir: Option<PathBuf>) -> Option<PathBuf> {
    TEST_LOG_DIR.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), dir))
}

#[cfg(test)]
pub(crate) fn append_line_with_limit_for_test(path: &Path, prev: &Path, line: &str, max_bytes: u64) {
    let _guard = LOG_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append_line_with_limit(path, prev, line, max_bytes);
}
