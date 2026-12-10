use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::idle_reaper::run_idle_release_tick;
use crate::ai::vram_reclaim::{
    clear_local_llm_activity, read_auto_unload_on_book_done, resolve_loopback_target,
    set_local_llm_activity_for_test, shrink_host_memory, trim_cuda_mempool, unload_loopback_llm,
    UnloadOutcome,
};
use crate::commands::settings::{save_setting_validated, validate_setting_key};
use crate::db::{paths::AppPaths, repo_settings, DbManager};

static RECLAIM_TEST_LOCK: Mutex<()> = Mutex::new(());

struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup_test_db(tag: &str) -> (TempDirGuard, Arc<DbManager>) {
    let dir = std::env::temp_dir().join(format!("nm-vram-{tag}-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::create_dir_all(&dir);
    let paths = AppPaths::from_root(dir.clone(), false).unwrap();
    (TempDirGuard(dir), Arc::new(DbManager::open(paths).unwrap()))
}

fn spawn_mock_http<F>(rt: &tokio::runtime::Runtime, responder: F) -> String
where
    F: Fn(&str) -> (&'static str, &'static str) + Send + Sync + 'static,
{
    let handler = Arc::new(responder);
    let port = rt.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let h = handler.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let (code, body) = h(first_line);
                    let reply = format!(
                        "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                });
            }
        });
        port
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn test_auto_unload_setting_whitelist_and_default() {
    let (_dir, db) = setup_test_db("setting");
    assert!(validate_setting_key("vram.auto_unload_llm_on_book_done").is_ok());
    assert!(!read_auto_unload_on_book_done(&db), "新库应默认关闭完成后立即卸载（改由 5 分钟闲置/关闭窗口卸载）");

    save_setting_validated(&db, "vram.auto_unload_llm_on_book_done".into(), serde_json::json!(true)).unwrap();
    assert!(read_auto_unload_on_book_done(&db));

    save_setting_validated(&db, "vram.auto_unload_llm_on_book_done".into(), serde_json::json!(false)).unwrap();
    assert!(!read_auto_unload_on_book_done(&db));

    assert!(save_setting_validated(&db, "vram.auto_unload_llm_on_book_done".into(), serde_json::json!(123)).is_err());
    assert!(save_setting_validated(&db, "vram.auto_unload_llm_on_book_done".into(), serde_json::json!("true")).is_err());
}

#[test]
fn test_unload_loopback_outcomes_for_basalt_and_ollama() {
    let _g = RECLAIM_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Runtime::new().unwrap();

    let basalt_ok = spawn_mock_http(&rt, |_| ("200 OK", r#"{"status":"unloaded"}"#));
    assert_eq!(rt.block_on(unload_loopback_llm(&basalt_ok, Some("Qwen4"))), UnloadOutcome::Unloaded);

    let basalt_idle = spawn_mock_http(&rt, |_| ("200 OK", r#"{"status":"not loaded"}"#));
    assert_eq!(rt.block_on(unload_loopback_llm(&basalt_idle, Some("Qwen4"))), UnloadOutcome::NotLoaded);

    let basalt_busy = spawn_mock_http(&rt, |_| ("409 Conflict", r#"{"error":"busy"}"#));
    assert_eq!(rt.block_on(unload_loopback_llm(&basalt_busy, Some("Qwen4"))), UnloadOutcome::Busy);

    let ollama_srv = spawn_mock_http(&rt, |line| {
        if line.contains("/v1/unload") {
            ("404 Not Found", r#"{"error":"not found"}"#)
        } else if line.contains("/api/generate") {
            ("200 OK", r#"{"done":true}"#)
        } else {
            ("404 Not Found", "{}")
        }
    });
    assert_eq!(
        rt.block_on(unload_loopback_llm(&ollama_srv, Some("qwen3.5:9b"))),
        UnloadOutcome::Unloaded
    );
    clear_local_llm_activity(&ollama_srv);
}

#[test]
fn test_idle_reaper_triggers_unload_even_when_visual_slots_empty() {
    let _g = RECLAIM_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (_dir, db) = setup_test_db("idle-llm");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    let hit = Arc::new(Mutex::new(0usize));
    let hit_c = hit.clone();

    let origin = spawn_mock_http(&rt, move |line| {
        if line.contains("/v1/unload") {
            *hit_c.lock().unwrap() += 1;
            ("200 OK", r#"{"status":"unloaded"}"#)
        } else {
            ("404 Not Found", "{}")
        }
    });

    assert!(!hub.has_loaded_slots(), "前置应保证视觉槽位为空（模拟整卷后状态）");
    set_local_llm_activity_for_test(&origin, Some("Qwen4"), Instant::now() - Duration::from_secs(400));
    repo_settings::set_setting(&db, "vram.idle_auto_release_secs".into(), serde_json::json!(60)).unwrap();

    let triggered = rt.block_on(run_idle_release_tick(&db, &hub, &lock));
    assert!(triggered, "即使视觉槽位为空，本地 LLM 闲置超时也必须触发自动卸载");
    assert_eq!(*hit.lock().unwrap(), 1);
    clear_local_llm_activity(&origin);
}

#[test]
fn test_shrink_host_memory_trim_mempool_and_resolve_loopback_target() {
    let (_dir, db) = setup_test_db("resolve");
    repo_settings::set_setting(
        &db,
        "translation.providers".into(),
        serde_json::json!([
            { "provider_id": "basalt-qwen4", "name": "Basalt", "base_url": "http://127.0.0.1:8080/v1", "model": "Qwen4-35B-A3B", "vlm_enabled": true },
            { "provider_id": "cloud", "name": "Cloud", "base_url": "https://api.openai.com/v1", "model": "gpt-4o-mini", "vlm_enabled": false }
        ]),
    )
    .unwrap();
    let local = resolve_loopback_target(&db, Some("basalt-qwen4"));
    assert_eq!(local, Some(("http://127.0.0.1:8080".to_string(), Some("Qwen4-35B-A3B".to_string()))));
    assert_eq!(resolve_loopback_target(&db, Some("cloud")), None);

    // 回收函数不返回结果，能观测的是回收之后库照常可用：读连接与单写者线程都没有被回收动作弄坏
    shrink_host_memory(Some(&db));
    trim_cuda_mempool();
    let one: i64 = db.read(|c| Ok(c.query_row("SELECT 1", [], |r| r.get(0))?)).unwrap();
    assert_eq!(one, 1, "回收之后读连接照常可用");
    repo_settings::set_setting(&db, "vram.reclaim.probe".into(), serde_json::json!(1)).unwrap();
    assert_eq!(repo_settings::get_all_settings(&db).unwrap()["vram.reclaim.probe"], 1, "回收之后单写者线程照常可用");
}
