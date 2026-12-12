use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::idle_reaper::{read_idle_release_secs, resolve_active_loopback_origin, run_idle_release_tick};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::ai::translate::{post_chat_completion, LlmEndpointConfig};
use crate::commands::settings::{list_providers_from_db, save_setting_validated, validate_setting_key};
use crate::db::repo_settings;
use crate::error::AppResult;
use crate::pipeline::region_ops::resolve_llm_config;
use crate::tests_final_audit::tmp_fa;

struct DummyDet;
impl DetectorEngine for DummyDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok(Vec::new())
    }
}

async fn read_http(sock: &mut tokio::net::TcpStream) -> (String, String) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 { break; }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                let req_line = head.lines().next().unwrap_or("").to_string();
                let body = String::from_utf8_lossy(&buf[pos + 4..pos + 4 + len]).into_owned();
                return (req_line, body);
            }
        }
    }
    (String::new(), String::new())
}

fn run_chat_sequence(
    rt: &tokio::runtime::Runtime,
    disable_thinking: bool,
    body: serde_json::Value,
    statuses: Vec<u16>,
) -> (AppResult<String>, Vec<serde_json::Value>) {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let recorded = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let rec_srv = recorded.clone();
    rt.spawn(async move {
        for code in statuses {
            if let Ok((mut sock, _)) = lis.accept().await {
                let (_, req_body) = read_http(&mut sock).await;
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&req_body) {
                    rec_srv.lock().unwrap().push(v);
                }
                let payload = if code == 200 {
                    r#"{"choices":[{"message":{"content":"ok"}}]}"#.to_string()
                } else {
                    format!(r#"{{"error":"status {code}"}}"#)
                };
                let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", payload.len(), payload);
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        }
    });
    let cfg = LlmEndpointConfig {
        base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None,
        vlm_enabled: false, disable_thinking, review_translation: false, timeout_secs: 15,
    };
    let res = rt.block_on(post_chat_completion(&reqwest::Client::new(), &cfg, &body));
    let reqs = recorded.lock().unwrap().clone();
    (res, reqs)
}

/// 老数据 StoredProvider 缺省 disable_thinking 时回环默认 true、云端默认 false，且显式值优先
#[test]
fn test_legacy_provider_disable_thinking_defaults_and_resolve() {
    let (_root, _paths, db) = tmp_fa("legacy-dt");
    let legacy = serde_json::json!([
        { "provider_id": "ollama-local", "name": "Ollama", "base_url": "http://127.0.0.1:11434/v1", "model": "qwen3.5:9b", "vlm_enabled": true },
        { "provider_id": "sakura-local", "name": "Sakura", "base_url": "http://localhost:8080/v1", "model": "sakura-14b", "vlm_enabled": false, "disable_thinking": false },
        { "provider_id": "openai-compat", "name": "OpenAI", "base_url": "https://api.openai.com/v1", "model": "gpt-4o-mini", "vlm_enabled": false },
        { "provider_id": "cloud-explicit", "name": "Cloud", "base_url": "https://api.deepseek.com/v1", "model": "deepseek-chat", "vlm_enabled": false, "disable_thinking": true }
    ]);
    repo_settings::set_setting(&db, "translation.providers".into(), legacy).unwrap();

    let list = list_providers_from_db(&db).unwrap();
    let by_id = |id: &str| list.iter().find(|p| p.provider_id == id).unwrap().disable_thinking;
    assert!(by_id("ollama-local"), "缺字段回环默认 true");
    assert!(!by_id("sakura-local"), "显式 false 优先");
    assert!(!by_id("openai-compat"), "缺字段云端默认 false");
    assert!(by_id("cloud-explicit"), "显式 true 优先");

    let cfg_default = resolve_llm_config(&db, Some("ollama-local")).unwrap();
    assert!(cfg_default.disable_thinking);

    let updated = serde_json::json!([
        { "provider_id": "ollama-local", "name": "Ollama", "base_url": "http://127.0.0.1:11434/v1", "model": "qwen3.5:9b", "vlm_enabled": true, "disable_thinking": false }
    ]);
    repo_settings::set_setting(&db, "translation.providers".into(), updated).unwrap();
    let cfg_explicit = resolve_llm_config(&db, Some("ollama-local")).unwrap();
    assert!(!cfg_explicit.disable_thinking);
}

/// disable_thinking 开关与 "off" -> "none" -> 无字段三级降级逻辑
#[test]
fn test_disable_thinking_switch_and_three_stage_fallback() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let base_body = serde_json::json!({ "model": "m", "messages": [] });

    let (r1, reqs1) = run_chat_sequence(&rt, false, base_body.clone(), vec![200]);
    assert_eq!(r1.unwrap(), "ok");
    assert_eq!(reqs1.len(), 1);
    assert!(reqs1[0].get("reasoning_effort").is_none());

    let (r2, reqs2) = run_chat_sequence(&rt, true, base_body.clone(), vec![200]);
    assert_eq!(r2.unwrap(), "ok");
    assert_eq!(reqs2.len(), 1);
    assert_eq!(reqs2[0]["reasoning_effort"], "off");

    let (r3, reqs3) = run_chat_sequence(&rt, true, base_body.clone(), vec![400, 200]);
    assert_eq!(r3.unwrap(), "ok");
    assert_eq!(reqs3.len(), 2);
    assert_eq!(reqs3[0]["reasoning_effort"], "off");
    assert_eq!(reqs3[1]["reasoning_effort"], "none");

    let (r4, reqs4) = run_chat_sequence(&rt, true, base_body.clone(), vec![422, 400, 200]);
    assert_eq!(r4.unwrap(), "ok");
    assert_eq!(reqs4.len(), 3);
    assert_eq!(reqs4[0]["reasoning_effort"], "off");
    assert_eq!(reqs4[1]["reasoning_effort"], "none");
    assert!(reqs4[2].get("reasoning_effort").is_none());

    let (r5, reqs5) = run_chat_sequence(&rt, true, base_body, vec![500]);
    assert!(r5.is_err());
    assert_eq!(reqs5.len(), 1);

    let preset_body = serde_json::json!({ "model": "m", "messages": [], "reasoning_effort": "low" });
    let (r6, reqs6) = run_chat_sequence(&rt, true, preset_body, vec![200]);
    assert_eq!(r6.unwrap(), "ok");
    assert_eq!(reqs6.len(), 1);
    assert_eq!(reqs6[0]["reasoning_effort"], "low");
}

/// vram.idle_auto_release_secs 白名单读写、EngineHub::release_if_idle 与后台闲置循环
#[test]
fn test_idle_release_setting_hub_and_reaper() {
    let (_root, _paths, db) = tmp_fa("idle-vram");
    assert!(validate_setting_key("vram.idle_auto_release_secs").is_ok());
    assert_eq!(read_idle_release_secs(&db), 300);

    for ok_val in [0, 60, 300, 3600] {
        save_setting_validated(&db, "vram.idle_auto_release_secs".into(), serde_json::json!(ok_val)).unwrap();
        assert_eq!(read_idle_release_secs(&db), ok_val);
    }
    for bad in [serde_json::json!(1), serde_json::json!(59), serde_json::json!(3601), serde_json::json!(-5), serde_json::json!(300.5), serde_json::json!("300"), serde_json::json!(true), serde_json::Value::Null] {
        assert!(save_setting_validated(&db, "vram.idle_auto_release_secs".into(), bad).is_err());
    }
    for ok_off in [-6, 0, 12] {
        save_setting_validated(&db, "inpaint.mask_dilate_offset".into(), serde_json::json!(ok_off)).unwrap();
    }
    for bad_off in [serde_json::json!(-7), serde_json::json!(13), serde_json::json!("0")] {
        assert!(save_setting_validated(&db, "inpaint.mask_dilate_offset".into(), bad_off).is_err());
    }
    for ok_conf in [0.15, 0.28, 0.65] {
        save_setting_validated(&db, "detector.conf_threshold".into(), serde_json::json!(ok_conf)).unwrap();
    }
    for bad_conf in [serde_json::json!(0.10), serde_json::json!(0.80), serde_json::json!("0.28")] {
        assert!(save_setting_validated(&db, "detector.conf_threshold".into(), bad_conf).is_err());
    }

    let hub = Arc::new(EngineHub::new());
    hub.set_last_activity_for_test(Some(Instant::now() - Duration::from_secs(400)));
    assert!(!hub.release_if_idle(Duration::from_secs(300)), "空槽位不触发释放");

    hub.seed_mock_engines(Some("det"), Some(Arc::new(DummyDet)), None, None, None, None);
    hub.set_last_activity_for_test(Some(Instant::now() - Duration::from_secs(120)));
    assert!(!hub.release_if_idle(Duration::from_secs(300)), "未超时不触发释放");

    hub.set_last_activity_for_test(Some(Instant::now() - Duration::from_secs(301)));
    assert!(hub.release_if_idle(Duration::from_secs(300)), "超时且有已加载槽位应释放");
    assert!(!hub.release_if_idle(Duration::from_secs(300)), "释放后再次调用应返回 false");

    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let unload_req = Arc::new(Mutex::new(None::<String>));
    let unload_srv = unload_req.clone();
    rt.spawn(async move {
        if let Ok((mut sock, _)) = lis.accept().await {
            let (req_line, _) = read_http(&mut sock).await;
            *unload_srv.lock().unwrap() = Some(req_line);
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        }
    });

    repo_settings::set_setting(&db, "translation.providers".into(), serde_json::json!([
        { "provider_id": "basalt-qwen4", "name": "Basalt", "base_url": format!("http://{addr}/v1"), "model": "Qwen4", "vlm_enabled": true, "disable_thinking": true }
    ])).unwrap();
    repo_settings::set_setting(&db, "translation.active_provider_id".into(), serde_json::json!("basalt-qwen4")).unwrap();
    assert_eq!(resolve_active_loopback_origin(&db).as_deref(), Some(format!("http://{addr}").as_str()));

    let db = Arc::new(db);
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    save_setting_validated(&db, "vram.idle_auto_release_secs".into(), serde_json::json!(0)).unwrap();
    hub.seed_mock_engines(Some("det"), Some(Arc::new(DummyDet)), None, None, None, None);
    hub.set_last_activity_for_test(Some(Instant::now() - Duration::from_secs(400)));
    assert!(!rt.block_on(run_idle_release_tick(&db, &hub, &lock)), "设为 0 关闭时跳过");

    save_setting_validated(&db, "vram.idle_auto_release_secs".into(), serde_json::json!(300)).unwrap();
    let held = lock.try_lock().unwrap();
    assert!(!rt.block_on(run_idle_release_tick(&db, &hub, &lock)), "pipeline_lock 被占用时跳过");
    drop(held);

    assert!(rt.block_on(run_idle_release_tick(&db, &hub, &lock)), "释放锁且超时后应成功释放并触发卸载探测");
    assert_eq!(unload_req.lock().unwrap().as_deref(), Some("post /v1/unload http/1.1"));
}
