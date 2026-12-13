//! G4 审核修复回归：流水线重排版不覆盖手动样式（NM-005）、取消中断在途翻译请求（NM-006）、
//! 429 / 5xx 退避重试（NM-029）、术语提取早于首次翻译请求（NM-032）、译完成擦未完成的页只补擦（NM-033）、
//! 看图纠错开启时页面预览图照常随翻译请求发出（NM-047）。
//! 流水线测试走 `run_staggered_core`：`run_book_pages` 需要 Tauri `AppHandle`，单测里构造不出来。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ai::engine_hub::EngineHub;
use crate::ai::translate::{translate_page_bubbles, TranslateBubbleInput};
use crate::ai::translate_retry::{is_retryable_status, retry_delay};
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_settings::set_setting;
use crate::pipeline::retypeset::run_retypeset_page;

use super::pipeline_support::{
    llm, mark_translate_resume, only_page, run_staggered, setup_book, spawn_mock, tpl, OkInp,
    GLOSSARY_PROMPT_MARK, TRANSLATED, TRANSLATE_PROMPT_MARK,
};

#[test]
fn high_quality_proofreads_draft_with_safe_partial_fallback() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let bubbles: Vec<_> = (0..3).map(|index| TranslateBubbleInput {
        id: index.to_string(), index, source_text: format!("原文-{index}"),
    }).collect();
    let first = serde_json::json!({ "0": "初稿", "1": "保留初稿", "2": "【待人工校对】" });
    let review = serde_json::json!({ "0": "校对译文", "2": "非候选" });
    for (high_quality, invalid_review) in [(false, false), (true, false), (true, true)] {
        let (first, review) = (first.clone(), review.clone());
        let (url, requests) = spawn_mock(&rt, Arc::new(move |index, _| {
            let content = match index {
                0 => first.to_string(),
                _ if invalid_review => "no translation".into(),
                _ => review.to_string(),
            };
            let response = serde_json::json!({"choices": [{"message": {"content": content}}]});
            (200, None, response.to_string(), 0)
        }));
        let cfg = crate::ai::translate::LlmEndpointConfig { mode: crate::ai::translation_mode::TranslationMode::legacy(high_quality), ..llm(url) };
        let result = rt.block_on(translate_page_bubbles(&reqwest::Client::new(), &cfg, &tpl(), &[], &[], &bubbles, None)).unwrap();
        assert_eq!(result.translations["0"], if high_quality && !invalid_review { "校对译文" } else { "初稿" });
        assert_eq!(result.translations["1"], "保留初稿");
        assert!(!result.translations.contains_key("2"), "占位文本不得作为成功译文");
        assert_eq!(result.missing_indices, [2]);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), if high_quality { 2 } else { 1 });
        if high_quality {
            assert!(requests[1].contains("待校对初稿") && requests[1].contains("原文-0"));
            assert!(!requests[1].contains("待人工校对"));
        }
    }
}

#[test]
fn pipeline_retypeset_keeps_manual_edited() {
    let (_root, db, _bid, pid) = setup_book("g4-retypeset", &["あ", "い"]);
    let regs = list_page_regions(&db, &pid).unwrap();
    let (manual, plain) = (regs[0].id.clone(), regs[1].id.clone());
    // 第 1 个框手动调过样式（manual_edited = 1），两个框都没有加任何锁
    db.write({
        let (manual, plain) = (manual.clone(), plain.clone());
        move |c| {
            c.execute("UPDATE regions SET manual_edited = 1, font_size = 77, style_json = '{\"note\":\"手工调过\"}' WHERE id = ?1", [&manual])?;
            c.execute("UPDATE regions SET font_size = 12, style_json = '{\"note\":\"自动\"}' WHERE id = ?1", [&plain])?;
            Ok(())
        }
    }).unwrap();
    set_setting(&db, "typeset.auto_font_size".into(), serde_json::json!(false)).unwrap();
    set_setting(&db, "typeset.default_font_size".into(), serde_json::json!(32)).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(run_retypeset_page(&db, &pid)).unwrap();

    let after = list_page_regions(&db, &pid).unwrap();
    let manual_after = after.iter().find(|r| r.id == manual).unwrap();
    let plain_after = after.iter().find(|r| r.id == plain).unwrap();
    assert_eq!((manual_after.font_size, manual_after.style_json.as_str()), (Some(77.0), "{\"note\":\"手工调过\"}"), "手动调过样式的气泡不得被流水线重排版覆盖");
    let plain_style: serde_json::Value = serde_json::from_str(&plain_after.style_json).unwrap();
    assert_eq!(plain_after.font_size, Some(32.0), "未手动编辑的气泡照常按全局设置重排版");
    assert!(plain_style.get("block_align").is_some(), "未手动编辑的气泡应写入全局排版样式: {}", plain_after.style_json);
}

#[test]
fn cancel_aborts_inflight_translation() {
    let (_root, db, bid, pid) = setup_book("g4-cancel", &["こんにちは"]);
    mark_translate_resume(&db, &bid, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    // 翻译请求 5 秒后才返回；收到请求 200ms 后点「停止」
    let request_seen = Arc::new(AtomicBool::new(false));
    let (base_url, requests) = spawn_mock(&rt, {
        let seen = request_seen.clone();
        Arc::new(move |_, _| { seen.store(true, Ordering::SeqCst); (200, None, TRANSLATED.to_string(), 5000) })
    });
    let cancel = Arc::new(AtomicBool::new(false));
    // 记下点「停止」的时刻：验收要求的是「取消之后 1 秒内返回」，流水线启动阶段花的时间不算在里面
    let cancel_at = Arc::new(Mutex::new(None::<Instant>));
    rt.spawn({
        let (cancel, seen, at) = (cancel.clone(), request_seen.clone(), cancel_at.clone());
        async move {
            while !seen.load(Ordering::SeqCst) { tokio::time::sleep(Duration::from_millis(5)).await; }
            tokio::time::sleep(Duration::from_millis(200)).await;
            *at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            cancel.store(true, Ordering::SeqCst);
        }
    });

    let (summary, _) = run_staggered(&rt, &db, &hub, &cancel, &bid, &llm(base_url));

    let since_cancel = cancel_at.lock().unwrap_or_else(|e| e.into_inner()).map(|t| t.elapsed().as_millis());
    assert!(since_cancel.is_some_and(|ms| ms < 1000), "点停止后应在 1 秒内返回，实际 {:?}ms", since_cancel);
    assert!(summary.canceled, "应以已取消返回: {summary:?}");
    assert_eq!((summary.failed, summary.succeeded), (0, 0), "被取消的页不算失败");
    assert_eq!(requests.lock().unwrap().len(), 1, "翻译请求应已发出并在途被丢弃");
    assert_eq!(only_page(&db, &bid).translate_status, "pending", "被取消的翻译不写成失败");
}

#[test]
fn translation_retries_on_429_with_backoff() {
    let (_root, db, bid, pid) = setup_book("g4-retry", &["こんにちは"]);
    mark_translate_resume(&db, &bid, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    // 前两次 429（第一次带 Retry-After: 1），第三次 200
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|idx, _| match idx {
        0 => (429, Some(1), r#"{"error":"rate limited"}"#.to_string(), 0),
        1 => (429, None, r#"{"error":"rate limited"}"#.to_string(), 0),
        _ => (200, None, TRANSLATED.to_string(), 0),
    }));

    let (summary, elapsed_ms) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &llm(base_url));

    assert_eq!(requests.lock().unwrap().len(), 3, "两次 429 后应重试到第三次");
    assert_eq!((summary.succeeded, summary.failed), (1, 0));
    assert!(elapsed_ms >= 3000, "两次重试应分别退避 1 秒与 2 秒，实际 {elapsed_ms}ms");
    let page = only_page(&db, &bid);
    assert_eq!(page.translate_status, "done");
    assert_eq!(list_page_regions(&db, &pid).unwrap()[0].translated_text, "译文", "重试成功后译文应写入");
}

#[test]
fn book_glossary_extracted_before_translation() {
    let lines = ["山田です", "東京へ行く", "鈴木と会う", "大阪で食べる", "田中が来た", "京都を見る"];
    let (_root, db, bid, pid) = setup_book("g4-glossary", &lines);
    mark_translate_resume(&db, &bid, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    // 术语提取请求返回空数组；翻译请求返回 6 个气泡的译文
    let translated = r#"{"choices":[{"message":{"content":"{\"0\":\"訳0\",\"1\":\"訳1\",\"2\":\"訳2\",\"3\":\"訳3\",\"4\":\"訳4\",\"5\":\"訳5\"}"}}]}"#;
    let (base_url, requests) = spawn_mock(&rt, Arc::new(move |_, body| {
        if body.contains(GLOSSARY_PROMPT_MARK) { (200, None, "[]".to_string(), 0) } else { (200, None, translated.to_string(), 0) }
    }));

    let (summary, _) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &llm(base_url));

    let bodies = requests.lock().unwrap().clone();
    let first_translate = bodies.iter().position(|b| b.contains(TRANSLATE_PROMPT_MARK)).expect("应有翻译请求");
    assert!(bodies[..first_translate].iter().any(|b| b.contains(GLOSSARY_PROMPT_MARK)), "整卷模式下术语提取必须早于首次翻译请求，实际顺序: {bodies:?}");
    assert!(bodies[..first_translate].iter().all(|b| b.contains(GLOSSARY_PROMPT_MARK)), "术语提取之前不应有别的请求");
    assert_eq!(bodies.iter().filter(|b| b.contains(TRANSLATE_PROMPT_MARK)).count(), 1);
    assert_eq!(summary.succeeded, 1);
}

#[test]
fn incremental_rerun_only_inpaints_when_translation_done() {
    let (_root, db, bid, pid) = setup_book("g4-inpaint-only", &["こんにちは"]);
    // 译文已完成、擦除失败，没有加任何锁，也没有底图
    db.write({
        let pid = pid.clone();
        move |c| {
            c.execute("UPDATE pages SET status = 'failed', translate_status = 'done', inpaint_status = 'failed', error_stage = 'inpaint', error_message = '擦除失败: x' WHERE id = ?1", [pid])?;
            Ok(())
        }
    }).unwrap();
    db.write({
        let pid = pid.clone();
        move |c| { c.execute("UPDATE regions SET translated_text = '既有译文' WHERE page_id = ?1", [pid])?; Ok(()) }
    }).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    // 只注入擦除引擎：若误走检测 / OCR / 翻译都会失败
    hub.seed_mock_engines(None, None, None, None, Some("i"), Some(Arc::new(OkInp)));
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, _| (500, None, "{}".to_string(), 0)));

    let (summary, _) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &llm(base_url));

    assert_eq!(requests.lock().unwrap().len(), 0, "译文已完成，不得再发翻译请求");
    assert_eq!((summary.succeeded, summary.failed), (1, 0));
    let page = only_page(&db, &bid);
    assert_eq!((page.translate_status.as_str(), page.inpaint_status.as_str(), page.status.as_str()), ("done", "done", "done"));
    assert_eq!(list_page_regions(&db, &pid).unwrap()[0].translated_text, "既有译文", "补擦不得改动已有译文");
}

/// NM-047：带编号框的页面预览图挪到阻塞线程池里渲染之后，看图纠错开启时翻译请求仍然带上它
#[test]
fn vlm_preview_is_rendered_and_sent_with_translation_request() {
    let (_root, db, bid, pid) = setup_book("g4-vlm-preview", &["こんにちは"]);
    mark_translate_resume(&db, &bid, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, _| (200, None, TRANSLATED.to_string(), 0)));
    let mut endpoint = llm(base_url);
    endpoint.mode = crate::ai::translation_mode::TranslationMode::Vision;

    let (summary, _) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &endpoint);

    assert_eq!((summary.succeeded, summary.failed), (1, 0), "{summary:?}");
    let bodies = requests.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let body = bodies.iter().find(|b| b.contains(TRANSLATE_PROMPT_MARK)).expect("应有翻译请求");
    assert!(
        body.contains(r#""type":"image_url""#) && body.contains("data:image/jpeg;base64,"),
        "看图纠错开启时翻译请求应带页面预览图: {body}"
    );
    assert_eq!(only_page(&db, &bid).translate_status, "done");
}

#[test]
fn retry_policy_delays_and_status_set() {
    let sec = |n: u64| Duration::from_secs(n);
    assert_eq!(retry_delay(0, None), sec(1));
    assert_eq!(retry_delay(1, None), sec(2));
    assert_eq!(retry_delay(2, None), sec(4));
    assert_eq!(retry_delay(3, None), sec(8));
    assert_eq!(retry_delay(9, None), sec(8), "指数退避有上限");
    assert_eq!(retry_delay(0, Some(5)), sec(5), "服务端要求等更久时遵循 Retry-After");
    assert_eq!(retry_delay(1, Some(1)), sec(2), "取退避与 Retry-After 中较大的");
    assert_eq!(retry_delay(0, Some(60)), sec(8), "遵循 Retry-After 但不超过上限");
    for status in [429u16, 502, 503, 504] {
        assert!(is_retryable_status(reqwest::StatusCode::from_u16(status).unwrap()), "{status} 应可重试");
    }
    for status in [200u16, 400, 401, 404, 500, 501] {
        assert!(!is_retryable_status(reqwest::StatusCode::from_u16(status).unwrap()), "{status} 不应重试");
    }
}
