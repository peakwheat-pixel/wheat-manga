use super::pipeline_support::*;
use crate::ai::{
    translate::*,
    translation_mode::{Capability, TranslationMode::*},
};
use crate::db::{models_pipeline::GlossaryTermItem, repo_regions::list_page_regions};
use crate::pipeline::translation_job::*;
use base64::Engine;
use serde_json::{json, Value};
use std::sync::Arc;

fn response(content: &str) -> (u16, Option<u64>, String, u64) {
    (
        200,
        None,
        json!({"choices":[{"message":{"content":content}}]}).to_string(),
        0,
    )
}

#[test]
fn four_modes_real_http_and_sqlite() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    for mode in [Text, TextReview, Vision, VisionReview] {
        let (_root, db, _, pid) = setup_book("mode-matrix", &["原文A"]);
        let rows = list_page_regions(&db, &pid).unwrap();
        let (url, log) = spawn_mock(
            &rt,
            Arc::new(|i, _| {
                response(if i == 0 {
                    r#"{"0":"初稿甲"}"#
                } else {
                    r#"{"0":"定稿甲"}"#
                })
            }),
        );
        let mut cfg = llm(url);
        cfg.mode = mode;
        let raw = rt.block_on(read_image(&db, &pid)).unwrap();
        let terms = [GlossaryTermItem {
            id: "t".into(),
            book_id: None,
            source_term: "原文".into(),
            target_term: "测试术语".into(),
            note: None,
            is_do_not_translate: false,
            updated_at: String::new(),
        }];
        let ctx = [TranslatePageContext {
            page_label: "前页".into(),
            lines: vec!["原文A 译文B".into()],
        }];
        let job = Job {
            db: &db,
            client: &reqwest::Client::new(),
            cfg: &cfg,
            template: &tpl(),
            glossary: &terms,
            image: Some(&raw),
            action: Action::Translate,
        };
        rt.block_on(job.run(&[&rows[0]], &[0], &ctx)).unwrap();
        let saved = list_page_regions(&db, &pid).unwrap().remove(0);
        assert_eq!(saved.translated_text, if mode.review() { "定稿甲" } else { "初稿甲" });
        assert_eq!(saved.source_text, "原文A");
        assert!(saved
            .style_json
            .contains(if mode.review() { "completed" } else { "not_required" }));
        let requests = log.lock().unwrap();
        assert_eq!(requests.len(), 1 + usize::from(mode.review()));
        let mut first = None;
        for (i, body) in requests.iter().enumerate() {
            let v: Value = serde_json::from_str(body).unwrap();
            assert_eq!(v["model"], "m");
            assert!(body.contains("测试术语") && body.contains("原文A 译文B") && body.contains("[0] 原文A"));
            assert_eq!(body.contains("初稿甲"), i == 1);
            let content = &v["messages"][1]["content"];
            if mode.vision() {
                let data = content[1]["image_url"]["url"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("data:image/jpeg;base64,")
                    .unwrap();
                let image =
                    image::load_from_memory(&base64::engine::general_purpose::STANDARD.decode(data).unwrap()).unwrap();
                assert!(image.width() <= 1024 && image.height() <= 1024);
                assert!(image.to_rgb8().pixels().any(|p| p[0] > 150 && p[1] < 100));
                assert_eq!(first.get_or_insert_with(|| data.to_owned()).as_str(), data);
            } else {
                assert!(content.is_string() && !body.contains("image_url") && !body.contains("data:image"));
            }
        }
    }
}

#[test]
fn failed_review_only_retries_draft() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (_root, db, bid, pid) = setup_book("mode-retry", &["原文"]);
    mark_translate_resume(&db, &bid, &pid);
    db.write(|c| { c.execute("UPDATE regions SET manual_edited=1", [])?; Ok(()) }).unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 => response(r#"{"0":"保留初稿"}"#),
            1 => (500, None, "error".into(), 0),
            _ => response(r#"{"0":"定稿"}"#),
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = VisionReview;
    let hub = Arc::new(crate::ai::engine_hub::EngineHub::new());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let run = || run_staggered(&rt, &db, &hub, &cancel, &bid, &cfg).0;
    assert_eq!(run().failed, 1);
    let draft = list_page_regions(&db, &pid).unwrap().remove(0);
    assert_eq!(draft.translated_text, "保留初稿");
    assert!(pending(&draft));
    let mut changed = draft.clone();
    changed.translated_text = "人工修订".into();
    assert!(!pending(&changed));
    changed = draft.clone();
    changed.source_text.push('！');
    assert!(!pending(&changed));
    let page = only_page(&db, &bid);
    assert_eq!(page.inpaint_status, "done");
    assert_eq!(page.translate_status, "failed");
    assert_eq!(run().succeeded, 1);
    let requests = log.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].contains("保留初稿") && requests[2].contains("image_url"));
    assert_eq!(list_page_regions(&db, &pid).unwrap()[0].translated_text, "定稿");
}

#[test]
fn strip_page_and_single_context() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (_root, db, bid, pid) = setup_book("mode-strip", &["一", "二", "三"]);
    let mut rows = list_page_regions(&db, &pid).unwrap();
    for (i, r) in rows.iter_mut().enumerate() {
        r.bbox_y = i as f64 * 0.4;
        r.bbox_h = 0.01;
    }
    let ctx = rt.block_on(context(&db, &bid, &pid, Some(&rows[1].id))).unwrap();
    assert_eq!(ctx.last().unwrap().lines, ["一", "三"]);
    let (url, log) = spawn_mock(&rt, Arc::new(|i, _| response(&format!("{{\"{i}\":\"译{i}\"}}"))));
    let mut cfg = llm(url);
    cfg.mode = Vision;
    let image = Arc::new(crate::ai::traits::ImageBuffer {
        width: 800,
        height: 16000,
        rgb: vec![200; 800 * 16000 * 3],
    });
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: Some(&image),
        action: Action::Translate,
    };
    let out = rt
        .block_on(job.run(&rows.iter().collect::<Vec<_>>(), &[0, 1, 2], &[]))
        .unwrap();
    assert_eq!(out.translations.len(), 3);
    let requests = log.lock().unwrap();
    assert_eq!(requests.len(), 3);
    for (i, body) in requests.iter().enumerate() {
        assert!(body.contains(&format!("[{i}] {}", rows[i].source_text)));
        let v: Value = serde_json::from_str(body).unwrap();
        let url = v["messages"][1]["content"][1]["image_url"]["url"].as_str().unwrap();
        let data = base64::engine::general_purpose::STANDARD
            .decode(url.split(',').nth(1).unwrap())
            .unwrap();
        let size = imagesize::blob_size(&data).unwrap();
        assert!(size.width > 300 && size.height <= 1024);
    }
}

#[test]
fn permission_and_validation() {
    for mode in [Vision, VisionReview] {
        assert!(mode.validate(Capability::Verified, false).is_err());
        assert!(mode.validate(Capability::Unknown, true).is_err());
        assert!(mode.validate(Capability::TextOnly, true).is_err());
        assert!(mode.validate(Capability::Vision, true).is_ok());
    }
    let inputs: Vec<_> = (0..3)
        .map(|index| TranslateBubbleInput {
            id: index.to_string(),
            index,
            source_text: "x".into(),
        })
        .collect();
    let out = parse_translation_json_detailed(r#"{"0":"甲","0":"乙","1":"","2":"丙","99":"多余"}"#, &inputs).unwrap();
    assert_eq!(out.missing_indices, [0, 1]);
    assert_eq!(out.translations.len(), 1);
    assert_eq!(out.translations["2"], "丙");
}

#[test]
#[ignore = "requires local qwen3.5:9b at 127.0.0.1:29461 and explicit practice fixture opt-in"]
fn local_practice_matrix() {
    assert_eq!(std::env::var("NM_PRACTICE_ONLY").as_deref(), Ok("1"));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let url = "http://127.0.0.1:29461/v1";
    let client = crate::security::endpoint::client_for_url(url).unwrap();
    let mut cfg = llm(url.into());
    cfg.model = "qwen3.5:9b".into();
    cfg.disable_thinking = true;
    cfg.timeout_secs = 120;
    let raw = Arc::new(
        crate::pipeline::mask_utils::decode_rgb_image(include_bytes!("../../../docs/user-guide/assets/practice.png"))
            .unwrap(),
    );
    for mode in [Text, TextReview, Vision, VisionReview] {
        let (_root, db, _, pid) = setup_book("practice", &["また明日！"]);
        let template = crate::db::repo_settings::list_prompt_templates(&db)
            .unwrap()
            .into_iter()
            .find(|t| t.category == "ja_casual")
            .unwrap();
        let mut row = list_page_regions(&db, &pid).unwrap().remove(0);
        (row.bbox_x, row.bbox_y, row.bbox_w, row.bbox_h) = (0.31, 0.31, 0.36, 0.08);
        cfg.mode = mode;
        let job = Job {
            db: &db,
            client: &client,
            cfg: &cfg,
            template: &template,
            glossary: &[],
            image: Some(&raw),
            action: Action::Translate,
        };
        let start = std::time::Instant::now();
        let out = rt.block_on(job.run(&[&row], &[0], &[])).unwrap();
        println!("practice {mode:?} {:?} {out:?}", start.elapsed());
        assert!(out.missing_indices.is_empty() && out.review_missing.is_empty() && out.review_error.is_none());
        assert_eq!(
            list_page_regions(&db, &pid).unwrap()[0].translated_text,
            out.translations[&row.id]
        );
    }
}

#[test]
fn context_rejection_trims_history_then_splits_with_images_and_original_ids() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url,log) = spawn_mock(&rt, Arc::new(|i,_| match i {
        0 | 1 => (400,None,"context_length_exceeded".into(),0),
        2 => response(r#"{"4":"甲"}"#),
        _ => response(r#"{"9":"乙"}"#),
    }));
    let mut cfg = llm(url);
    cfg.mode = Vision;
    let rows = [4,9].map(|index| TranslateBubbleInput {
        index, id:index.to_string(), source_text:format!("待译{index}"),
    });
    let ctx = [TranslatePageContext{page_label:"前页".into(),lines:vec!["较早参考".into()]}];
    let job = TranslationRequest {
        cfg:&cfg,client:&reqwest::Client::new(), template:&tpl(), glossary:&[], context_window:&ctx,
        bubbles:&rows,preview:Some("fixture"),transcribe:false,
    };
    let out = rt.block_on(job.round(None)).unwrap();
    assert_eq!(out.translations["4"],"甲");
    assert_eq!(out.translations["9"],"乙");
    let bodies = log.lock().unwrap();
    assert_eq!(bodies.len(),4);
    assert!(bodies[0].contains("较早参考"));
    assert!(bodies[1..].iter().all(|s|!s.contains("较早参考") && s.contains("image_url")));
    assert!(bodies[2].contains("[4]") && !bodies[2].contains("[9]"));
    assert!(bodies[3].contains("[9]") && !bodies[3].contains("[4]"));
}
