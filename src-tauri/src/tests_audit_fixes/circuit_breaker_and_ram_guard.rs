//! 回归测试：本机 RAM low 诊断透出、暂态资源 500 退避重试、批处理连续故障熔断器。

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use reqwest::StatusCode;

use super::pipeline_support::*;
use crate::ai::engine_hub::EngineHub;
use crate::ai::translate_retry::{is_retryable_local_resource_error, send_chat_with_retry};
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::error::AppError;
use crate::media::importer::import_folder;
use crate::pipeline::circuit_breaker::{ServiceCircuitBreaker, CONSECUTIVE_SERVICE_FAILURE_THRESHOLD};
use crate::pipeline::orchestrator::BookPipelineParams;
use crate::pipeline::page_runner::TranslationSource;
use crate::pipeline::staggered::run_staggered_core;
use crate::security::credentials::safe_http_error_summary;
use crate::tests_final_audit::tmp_fa;

#[test]
fn ram_low_http_500_shows_diagnostic_hint_without_leaking_arbitrary_text() {
    let raw = r#"{"error":{"type":"server_error","code":"server_error","message":"RAM low (1655 MiB free < 2048 MiB guard): request stopped; other programs took 2891 MiB since the engine was ready"}}"#;
    let summary = safe_http_error_summary("翻译接口返回错误", StatusCode::INTERNAL_SERVER_ERROR, raw, &[]);
    assert!(summary.contains("HTTP 500"), "{summary}");
    assert!(summary.contains("server_error"), "{summary}");
    assert!(summary.contains("本机可用内存不足"), "{summary}");
    assert!(summary.contains("1655 MiB") && summary.contains("2048 MiB"), "{summary}");

    // 携带自定义漫画原文或密钥时仍绝不泄露
    let secret = "sk-cb-SECRET-TOKEN";
    let custom = format!(r#"{{"error":{{"code":"CUSTOM_CODE","message":"漫画原文 第一话 {secret}"}}}}"#);
    let safe = safe_http_error_summary("翻译接口返回错误", StatusCode::INTERNAL_SERVER_ERROR, &custom, &[secret]);
    assert!(!safe.contains("漫画原文") && !safe.contains(secret) && !safe.contains("CUSTOM_CODE"), "{safe}");
}

#[test]
fn local_ram_low_retries_and_recovers_while_generic_500_or_remote_does_not() {
    assert!(is_retryable_local_resource_error(
        "http://127.0.0.1:8080/v1",
        StatusCode::INTERNAL_SERVER_ERROR,
        r#"{"error":{"message":"RAM low (1655 MiB free < 2048 MiB guard)"}}"#
    ));
    assert!(!is_retryable_local_resource_error(
        "http://127.0.0.1:8080/v1",
        StatusCode::INTERNAL_SERVER_ERROR,
        "bad response"
    ));
    assert!(!is_retryable_local_resource_error(
        "https://api.example.com/v1",
        StatusCode::INTERNAL_SERVER_ERROR,
        "RAM low"
    ));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let ram_body = r#"{"error":{"type":"server_error","message":"RAM low (1655 MiB free < 2048 MiB guard)"}}"#;
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(move |i, _| {
            if i < 2 {
                (500, None, ram_body.to_string(), 0)
            } else {
                (200, None, TRANSLATED.to_string(), 0)
            }
        }),
    );
    let cfg = llm(url.clone());
    let endpoint = format!("{url}/chat/completions");
    let client = reqwest::Client::new();
    let body = serde_json::json!({"model":"m","messages":[{"role":"user","content":"hi"}]});
    let (status, text) = rt
        .block_on(send_chat_with_retry(&client, &endpoint, &cfg, &body, &[]))
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(text.contains("译文"), "{text}");
    assert_eq!(log.lock().unwrap().len(), 3, "两次暂态 500 重试后第 3 次成功");
}

#[test]
fn circuit_breaker_ignores_page_level_errors_and_halts_staggered_on_consecutive_500() {
    let mut cb = ServiceCircuitBreaker::new(3);
    assert!(cb.record_failure(&AppError::Validation("翻译接口返回错误 (HTTP 500, code: server_error)".into())).is_none());
    assert!(cb.record_failure(&AppError::Validation("翻译接口返回错误 (HTTP 500, code: server_error)".into())).is_none());
    // 单页漏翻或解析错误说明服务端仍在响应，重置连续服务故障计数
    assert!(cb.record_failure(&AppError::Validation("部分气泡漏翻（共 1 处）".into())).is_none());
    assert!(cb.record_failure(&AppError::Validation("翻译接口返回错误 (HTTP 500, code: server_error)".into())).is_none());
    assert!(cb.record_failure(&AppError::Validation("翻译接口返回错误 (HTTP 500, code: server_error)".into())).is_none());
    assert!(cb.record_failure(&AppError::Validation("翻译接口返回错误 (HTTP 500, code: server_error)".into())).is_some());

    // 构造 8 页均已擦除待翻译的书，mock 服务始终返回 RAM low 500，验证第 5 页后触发熔断
    let (root, _paths, db) = tmp_fa("cb-halt");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=8 {
        RgbImage::from_pixel(40, 40, Rgb([200, 200, 200])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "ko".into(), "skip".into()).unwrap();
    crate::db::repo_settings::set_setting(&db, "translation.concurrency".into(), serde_json::json!(1)).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    assert_eq!(pages.len(), 8);
    for p in &pages {
        let inserts = vec![DetectedRegionInsert {
            sort_order: 0,
            panel_index: None,
            bbox_x: 0.1,
            bbox_y: 0.1,
            bbox_w: 0.3,
            bbox_h: 0.1,
            polygon_json: None,
            in_bubble: true,
            is_sfx: false,
            writing_mode: "horizontal".into(),
        }];
        let reg = replace_unlocked_regions(&db, p.id.clone(), inserts).unwrap().pop().unwrap();
        db.write({
            let rid = reg.id;
            move |c| {
                c.execute("UPDATE regions SET source_text = '안녕' WHERE id = ?1", [rid])?;
                Ok(())
            }
        })
        .unwrap();
        mark_translate_resume(&db, &book.id, &p.id);
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    let translate_calls = Arc::new(AtomicUsize::new(0));
    let translate_calls_c = translate_calls.clone();
    let ram_body = r#"{"error":{"type":"server_error","code":"server_error","message":"RAM low (1655 MiB free < 2048 MiB guard)"}}"#;
    let (url, _) = spawn_mock(
        &rt,
        Arc::new(move |_, body| {
            if body.contains(TRANSLATE_PROMPT_MARK) {
                translate_calls_c.fetch_add(1, Ordering::Relaxed);
            }
            (500, None, ram_body.to_string(), 0)
        }),
    );
    let cfg = llm(url);
    let tpl_item = tpl();
    let hub = Arc::new(EngineHub::new());
    let cancel = Arc::new(AtomicBool::new(false));
    let params = BookPipelineParams {
        book_id: &book.id,
        only_page_id: None,
        page_indices: None,
        retry_failed_only: false,
        only_branch: None,
        staggered: true,
        template_id: None,
        provider_id: None,
    };
    let mut events = Vec::new();
    let summary = rt
        .block_on(run_staggered_core(
            &db,
            &hub,
            &mock_reg(),
            &cancel,
            params,
            Some(TranslationSource::Resolved(&cfg, &tpl_item)),
            |ev| events.push(ev),
        ))
        .unwrap();

    assert_eq!(summary.failed, CONSECUTIVE_SERVICE_FAILURE_THRESHOLD);
    assert!(summary.halt_reason.as_deref().is_some_and(|r| r.contains("本机可用内存不足")), "{:?}", summary.halt_reason);
    assert_eq!(events.last().map(|e| e.stage.as_str()), Some("halted"));
    // 5 页 × (1 首次 + 2 本机暂态重试) = 15 次，绝不会继续请求剩下 3 页
    assert_eq!(translate_calls.load(Ordering::Relaxed), CONSECUTIVE_SERVICE_FAILURE_THRESHOLD * 3);
    let after = list_pages(&db, &book.id).unwrap();
    assert_eq!(after.iter().filter(|p| p.translate_status == "failed").count(), CONSECUTIVE_SERVICE_FAILURE_THRESHOLD);
    assert_eq!(after.iter().filter(|p| p.translate_status == "pending").count(), 3);
}

#[test]
fn staggered_concurrent_translation_runs_in_parallel_and_validates_settings() {
    use crate::commands::settings_validation::{validate_setting_key, validate_setting_value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    assert!(validate_setting_key("translation.concurrency").is_ok());
    assert!(validate_setting_value("translation.concurrency", &serde_json::json!(1)).is_ok());
    assert!(validate_setting_value("translation.concurrency", &serde_json::json!(8)).is_ok());
    assert!(validate_setting_value("translation.concurrency", &serde_json::json!(0)).is_err());
    assert!(validate_setting_value("translation.concurrency", &serde_json::json!(9)).is_err());

    let (root, _paths, db) = tmp_fa("conc-par");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=4 {
        RgbImage::from_pixel(40, 40, Rgb([200, 200, 200])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "ko".into(), "skip".into()).unwrap();
    crate::db::repo_settings::set_setting(&db, "translation.concurrency".into(), serde_json::json!(2)).unwrap();
    crate::db::repo_settings::set_setting(&db, "glossary.auto_extract_on_book_run".into(), serde_json::json!(false)).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    for p in &pages {
        let reg = replace_unlocked_regions(&db, p.id.clone(), vec![DetectedRegionInsert {
            sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.1,
            polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
        }]).unwrap().pop().unwrap();
        db.write({ let rid = reg.id; move |c| { c.execute("UPDATE regions SET source_text = '안녕' WHERE id = ?1", [rid])?; Ok(()) } }).unwrap();
        mark_translate_resume(&db, &book.id, &p.id);
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (active_s, peak_s) = (active.clone(), peak.clone());
    rt.spawn(async move {
        while let Ok((mut sock, _)) = lis.accept().await {
            let (ac, pk) = (active_s.clone(), peak_s.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let cur = ac.fetch_add(1, Ordering::SeqCst) + 1;
                pk.fetch_max(cur, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                ac.fetch_sub(1, Ordering::SeqCst);
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", TRANSLATED.len(), TRANSLATED);
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let cfg = llm(format!("http://{addr}/v1"));
    let tpl_item = tpl();
    let hub = Arc::new(EngineHub::new());
    let cancel = Arc::new(AtomicBool::new(false));
    let params = BookPipelineParams {
        book_id: &book.id, only_page_id: None, page_indices: None, retry_failed_only: false,
        only_branch: None, staggered: true, template_id: None, provider_id: None,
    };
    let summary = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &cancel, params, Some(TranslationSource::Resolved(&cfg, &tpl_item)), |_| {},
    )).unwrap();
    assert_eq!((summary.succeeded, summary.failed), (4, 0));
    assert!(peak.load(Ordering::SeqCst) >= 2, "应真正存在至少 2 路并发在途请求，实际峰值 {}", peak.load(Ordering::SeqCst));
}

#[test]
fn list_pages_clean_file_missing_matches_read_dir_fast_path() {
    let (root, _paths, db) = tmp_fa("clean-readdir");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=2 {
        RgbImage::from_pixel(40, 40, Rgb([200, 200, 200])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    for p in &pages {
        mark_translate_resume(&db, &book.id, &p.id);
    }
    let p2_clean = db.paths().clean_cache_dir.join(&book.id).join(format!("{}.png", pages[1].id));
    fs::remove_file(&p2_clean).unwrap();
    let after = list_pages(&db, &book.id).unwrap();
    assert!(!after[0].clean_file_missing);
    assert!(after[1].clean_file_missing);
}
