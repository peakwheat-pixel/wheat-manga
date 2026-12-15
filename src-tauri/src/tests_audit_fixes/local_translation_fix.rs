use super::pipeline_support::*;
use crate::ai::translate::{translate_page_bubbles, TranslateBubbleInput};
use crate::db::repo_page_status::recover_interrupted_pages;
use crate::pipeline::orchestrator::select_target_pages;
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn interrupted_queue_is_not_a_failed_translation() {
    let (_root, db, bid, pid) = setup_book("interrupted-queue", &["test"]);
    mark_translate_resume(&db, &bid, &pid);
    db.write(|c| {
        c.execute(
            "UPDATE pages SET status='failed',translate_status='failed',error_stage='interrupted',
          error_message='上次运行异常中断，可一键重跑失败页'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    for _ in 0..2 {
        recover_interrupted_pages(&db).unwrap();
        let page = only_page(&db, &bid);
        assert_eq!(page.status, "inpainted");
        assert_eq!(page.translate_status, "pending");
        assert_eq!(page.inpaint_status, "done");
        assert!(!page.clean_file_missing);
        assert!(page.error_message.is_none());
        let pages = [page];
        assert!(select_target_pages(&pages, None, true, None, None)
            .0
            .is_empty());
        assert_eq!(
            select_target_pages(&pages, None, false, None, None).0.len(),
            1
        );
    }
    db.write(|c| {
        c.execute(
            "UPDATE pages SET status='failed',translate_status='failed',error_stage='translate',
          error_message='HTTP 400'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    recover_interrupted_pages(&db).unwrap();
    let page = only_page(&db, &bid);
    assert_eq!(page.error_message.as_deref(), Some("HTTP 400"));
    assert_eq!(
        select_target_pages(&[page], None, true, None, None).0.len(),
        1
    );
}

#[test]
fn rounded_centers_preserve_text() {
    for i in 1..980 {
        let x = i as f32 / 1000.;
        let w = 0.011216969;
        let text = [x, x, w, w];
        let b = crate::ai::detector_bbox::expand_region_bbox(text, Some(text), true);
        assert!(b[0] <= x && b[1] <= x && b[2] >= w - 1e-6 && b[3] >= w - 1e-6);
    }
}

#[test]
fn basalt_schema_and_partial_repair_respect_indices() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| {
            let content = if i == 0 {
                r#"{"3":"保留"}"#
            } else {
                r#"{"3":"另一条","7":"补齐"}"#
            };
            (
                200,
                None,
                serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string(),
                0,
            )
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-test".into());
    let bubbles = [3, 7].map(|index| TranslateBubbleInput {
        id: index.to_string(),
        index,
        source_text: "test".into(),
    });
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let result = rt
        .block_on(
            crate::security::endpoint::TEST_APPROVAL.scope(
                Arc::new(AtomicBool::new(false)),
                async {
                    translate_page_bubbles(&client, &cfg, &tpl(), &[], &[], &bubbles, None).await
                },
            ),
        )
        .unwrap();
    assert_eq!(result.translations["3"], "保留");
    assert_eq!(result.translations["7"], "补齐");
    assert!(result.missing_indices.is_empty());
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 2);
    let body: serde_json::Value = serde_json::from_str(&log[0]).unwrap();
    assert_eq!(
        body["response_format"]["json_schema"]["schema"]["required"],
        serde_json::json!(["3", "7"])
    );
}

#[test]
fn fallback_when_grammar_unavailable_then_invalid_json() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, body| {
            if body.contains("response_format") {
                return (400, None, "{}".into(), 0);
            }
            if i == 1 {
                return (
                    200,
                    None,
                    r#"{"choices":[{"message":{"content":"bad"}}]}"#.into(),
                    0,
                );
            }
            (200, None, TRANSLATED.into(), 0)
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-local".into());
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let bubbles = [TranslateBubbleInput {
        id: "a".into(),
        index: 0,
        source_text: "test".into(),
    }];
    let result = rt
        .block_on(
            crate::security::endpoint::TEST_APPROVAL.scope(
                Arc::new(AtomicBool::new(false)),
                async {
                    translate_page_bubbles(&client, &cfg, &tpl(), &[], &[], &bubbles, None).await
                },
            ),
        )
        .unwrap();
    assert_eq!(result.translations["a"], "译文");
    assert_eq!(log.lock().unwrap().len(), 4);
}

#[test]
fn local_400_drops_only_previous_pages() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|_, body| {
            if body.contains("old-context") {
                return (
                    400,
                    None,
                    r#"{"error":{"type":"invalid_request_error"}}"#.into(),
                    0,
                );
            }
            (200, None, TRANSLATED.into(), 0)
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-test".into());
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let bubbles = [TranslateBubbleInput {
        id: "a".into(),
        index: 0,
        source_text: "current-input".into(),
    }];
    let history = [crate::ai::translate::TranslatePageContext {
        page_label: "p".into(),
        lines: vec!["old-context".into()],
    }];
    let result = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async {
                translate_page_bubbles(&client, &cfg, &tpl(), &[], &history, &bubbles, None).await
            },
        ))
        .unwrap();
    assert_eq!(result.translations["a"], "译文");
    let calls = log.lock().unwrap();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|s| s.contains("current-input")));
    assert!(!calls.last().unwrap().contains("old-context"));
}

#[test]
fn basalt_schema_falls_back_from_off_to_none_before_stripping_format() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|_, body| {
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            if v["reasoning_effort"] == "off" {
                return (400, None, r#"{"error":{"message":"invalid reasoning_effort"}}"#.into(), 0);
            }
            (200, None, r#"{"choices":[{"message":{"content":"{\"0\":\"译文\"}"}}]}"#.into(), 0)
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-plan3-gemma4-26b".into());
    cfg.disable_thinking = true;
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let bubbles = [TranslateBubbleInput {
        id: "a".into(),
        index: 0,
        source_text: "test".into(),
    }];
    let result = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &[], &[], &bubbles, None).await },
        ))
        .unwrap();
    assert_eq!(result.translations["a"], "译文");
    let calls = log.lock().unwrap();
    assert_eq!(calls.len(), 2);
    let second: serde_json::Value = serde_json::from_str(&calls[1]).unwrap();
    assert_eq!(second["reasoning_effort"], "none");
    assert!(second.get("response_format").is_some());
}
