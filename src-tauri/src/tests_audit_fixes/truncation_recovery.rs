use super::pipeline_support::*;
use crate::ai::glossary::extract_book_glossary;
use crate::ai::translate::*;
use crate::ai::translate_budget::{estimate_max_tokens, has_degenerate_repetition};
use crate::ai::translation_mode::TranslationMode;
use crate::db::repo_regions::list_page_regions;
use crate::error::AppError;
use crate::pipeline::translation_job::{Action, Job};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{atomic::AtomicBool, Arc};

fn ok_resp(content: &str) -> (u16, Option<u64>, String, u64) {
    (200, None, json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}).to_string(), 0)
}

fn finish_resp(reason: &str, content: &str) -> (u16, Option<u64>, String, u64) {
    (
        200,
        None,
        json!({
            "choices":[{"finish_reason":reason,"message":{"content":content}}],
            "usage":{"prompt_tokens":900,"completion_tokens":1024,"total_tokens":1924}
        })
        .to_string(),
        0,
    )
}

#[test]
fn estimate_max_tokens_and_degenerate_repetition_guard() {
    let mut cfg = llm("http://127.0.0.1:8080/v1".into());
    let small = [TranslateBubbleInput { id: "1".into(), index: 0, source_text: "ありがとう".into() }];
    // 开启思考模式时不强加紧上限
    cfg.disable_thinking = false;
    assert_eq!(estimate_max_tokens(&cfg, &small, None, false), None);

    // 关闭思考模式：单框保底 1024，放宽后保底 1536；长文本（美漫/条漫）上浮至最高 4096
    cfg.disable_thinking = true;
    assert_eq!(estimate_max_tokens(&cfg, &small, None, false), Some(1024));
    assert_eq!(estimate_max_tokens(&cfg, &small, None, true), Some(1536));
    let long = [TranslateBubbleInput { id: "1".into(), index: 0, source_text: "a".repeat(2000) }];
    assert_eq!(estimate_max_tokens(&cfg, &long, None, false), Some(4096));

    // 正常拟声与长对白绝不误杀
    assert!(!has_degenerate_repetition("ああああっ", "啊啊啊啊啊！"));
    assert!(!has_degenerate_repetition("ヤダヤダヤダ", "不要不要不要！"));
    assert!(!has_degenerate_repetition("……", "…………"));
    // 明显复读退化必须拦截
    assert!(has_degenerate_repetition("んっ", &"啊".repeat(24)));
    assert!(has_degenerate_repetition("んっ", &"不要啊，".repeat(35)));
}

#[test]
fn distinguishes_content_filter_without_retrying() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(&rt, Arc::new(|_, _| finish_resp("content_filter", "")));
    let mut cfg = llm(url);
    cfg.disable_thinking = true;
    let bubbles = [TranslateBubbleInput { id: "b0".into(), index: 0, source_text: "テスト".into() }];
    let req = TranslationRequest {
        transcribe: false,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        context_window: &[],
        bubbles: &bubbles,
        preview: None,
    };
    let err = rt.block_on(req.round(None)).unwrap_err();
    assert!(matches!(err, AppError::ContentFiltered), "unexpected err: {err:?}");
    assert_eq!(log.lock().unwrap().len(), 1, "content_filter 不应触发截断重试");
}

#[test]
fn four_tier_truncation_recovery_split_and_schema_bypass() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            match i {
                0 => finish_resp("length", r#"{"0":"啊啊啊"#), // Tier 0 截断
                1 => finish_resp("length", r#"{"0":"啊啊啊"#), // Tier 1 破环仍截断
                2 => finish_resp("length", r#"{"0":"啊啊啊"#), // Tier 2 去历史仍截断
                3 => ok_resp(r#"{"0":"左气泡成功"}"#),         // Tier 3 二分左子批成功
                4 => finish_resp("length", r#"{"1":"唔唔唔"#), // Tier 3 二分右子批仍被 schema 锁死
                _ => {
                    assert!(v.get("response_format").is_none(), "Tier 4 必须剥离 response_format");
                    ok_resp(r#"{"1":"右气泡兜底成功"}"#)
                }
            }
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-test-trunc".into());
    cfg.disable_thinking = true;
    let bubbles = [
        TranslateBubbleInput { id: "id0".into(), index: 0, source_text: "んっ".into() },
        TranslateBubbleInput { id: "id1".into(), index: 1, source_text: "ありがとう".into() },
    ];
    let ctx = [TranslatePageContext { page_label: "第 1 页".into(), lines: vec!["前文参考".into()] }];
    let req = TranslationRequest {
        transcribe: false,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        context_window: &ctx,
        bubbles: &bubbles,
        preview: None,
    };
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { req.round(None).await },
        ))
        .unwrap();
    assert_eq!(out.translations["id0"], "左气泡成功");
    assert_eq!(out.translations["id1"], "右气泡兜底成功");
    let reqs = log.lock().unwrap();
    assert_eq!(reqs.len(), 6);
    let r0: Value = serde_json::from_str(&reqs[0]).unwrap();
    let r1: Value = serde_json::from_str(&reqs[1]).unwrap();
    let r2: Value = serde_json::from_str(&reqs[2]).unwrap();
    assert_eq!(r0["max_tokens"], 1024);
    assert!(r0.get("frequency_penalty").is_none());
    assert!(r1["frequency_penalty"].as_f64().unwrap() > 0.0);
    assert!(r1["repetition_penalty"].as_f64().unwrap() > 1.0);
    assert_eq!(r1["max_tokens"], 1536);
    assert!(r2["frequency_penalty"].as_f64().unwrap() > 0.0);
    assert!(reqs[1].contains("前文参考") && !reqs[2].contains("前文参考"));
}

#[test]
fn degenerate_repeat_stop_response_triggers_anti_repeat_retry() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let junk = json!({"0": "啊".repeat(32)}).to_string();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(move |i, _| if i == 0 { ok_resp(&junk) } else { ok_resp(r#"{"0":"正常译文"}"#) }),
    );
    let mut cfg = llm(url);
    cfg.disable_thinking = true;
    let bubbles = [TranslateBubbleInput { id: "id0".into(), index: 0, source_text: "ああっ".into() }];
    let req = TranslationRequest {
        transcribe: false,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        context_window: &[],
        bubbles: &bubbles,
        preview: None,
    };
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { req.round(None).await },
        ))
        .unwrap();
    assert_eq!(out.translations["id0"], "正常译文");
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[test]
fn orthogonal_400_fallback_strips_penalty_and_swaps_max_tokens_preserving_schema() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|_, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            if v.get("repetition_penalty").is_some() {
                return (400, None, r#"{"error":{"message":"unknown parameter repetition_penalty"}}"#.into(), 0);
            }
            if v.get("max_tokens").is_some() {
                return (400, None, r#"{"error":{"message":"unsupported max_tokens, use max_completion_tokens"}}"#.into(), 0);
            }
            assert!(v.get("response_format").is_some(), "绝不能误剥 response_format");
            assert!(v.get("max_completion_tokens").is_some(), "应自动改写为 max_completion_tokens");
            ok_resp(r#"{"0":"兼容成功"}"#)
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-test-trunc".into());
    cfg.disable_thinking = true;
    let body = json!({
        "model": "m",
        "max_tokens": 1024,
        "repetition_penalty": 1.12,
        "frequency_penalty": 0.35,
        "response_format": {"type":"json_schema","json_schema":{"name":"t","strict":true,"schema":{"type":"object"}}},
        "messages": [{"role":"user","content":"hi"}]
    });
    let raw = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { post_chat_completion(&reqwest::Client::new(), &cfg, &body).await },
        ))
        .unwrap();
    assert!(raw.contains("兼容成功"));
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[test]
fn multi_batch_review_failure_keeps_first_error_and_continues_remaining_batches() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    // 9 个气泡（in_bubble=false 触发 needs_detail → 切成 8 + 1 两批）
    let texts = ["一", "二", "三", "四", "五", "六", "七", "八", "九"];
    let (_root, db, _bid, pid) = setup_book("multi-batch-rev", &texts);
    db.write({
        let pid = pid.clone();
        move |c| {
            c.execute("UPDATE regions SET in_bubble = 0 WHERE page_id = ?1", [pid])?;
            Ok(())
        }
    })
    .unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    let refs: Vec<_> = rows.iter().collect();
    let ids: Vec<usize> = (0..rows.len()).collect();
    let mut first_draft = HashMap::new();
    for i in 0..8 {
        first_draft.insert(i.to_string(), format!("初稿{i}"));
    }
    let first_json = serde_json::to_string(&first_draft).unwrap();
    let (url, _log) = spawn_mock(
        &rt,
        Arc::new(move |i, _| match i {
            0 => ok_resp(&first_json),             // 第 1 批初稿成功
            1 => finish_resp("content_filter", ""), // 第 1 批校对失败
            2 => ok_resp(r#"{"8":"第九初稿"}"#),    // 第 2 批初稿应继续执行
            _ => ok_resp(r#"{"8":"第九定稿"}"#),    // 第 2 批校对成功
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = TranslationMode::VisionReview;
    cfg.disable_thinking = true;
    let raw_img = rt.block_on(crate::pipeline::translation_job::read_image(&db, &pid)).unwrap();
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: Some(&raw_img),
        action: Action::Translate,
    };
    let out = rt.block_on(job.run(&refs, &ids, &[])).unwrap();
    assert!(out.review_error.as_deref().is_some_and(|e| e.contains("内容安全过滤")));
    assert_eq!(out.review_missing.len(), 8);
    let saved = list_page_regions(&db, &pid).unwrap();
    assert_eq!(saved[8].translated_text, "第九定稿", "第 2 批不应因第 1 批校对失败而被连坐中断");
}

#[test]
fn glossary_extract_retries_once_on_truncation() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (_root, db, bid, _pid) = setup_book("glossary-trunc", &["美紗おはよう", "美紗ちゃん"]);
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, body| {
            let v: Value = serde_json::from_str(body).unwrap();
            assert_eq!(v["max_tokens"], 2048);
            if i == 0 {
                finish_resp("length", "[{\"source_term\":\"美紗\"")
            } else {
                assert!(v["frequency_penalty"].as_f64().unwrap() > 0.0);
                ok_resp(r#"[{"source_term":"美紗","target_term":"美纱","is_do_not_translate":false,"note":"人名"}]"#)
            }
        }),
    );
    let mut cfg = llm(url);
    cfg.disable_thinking = true;
    let terms = rt.block_on(extract_book_glossary(&db, &reqwest::Client::new(), &cfg, &bid)).unwrap();
    assert!(terms.iter().any(|t| t.source_term == "美紗" && t.target_term == "美纱"));
    assert_eq!(log.lock().unwrap().len(), 2);
}
