//! 禁翻词词边界匹配与定向补正回归测试：
//! 覆盖粘连 OCR（如 `YOOCHERRYOKAY...`）、英文子串防误杀、定向低温补正、
//! 补正后保留合法译文（不冒充漏翻）以及校对轮次防回退。

use std::sync::{atomic::AtomicBool, Arc};

use super::pipeline_support::*;
use crate::ai::translate::{term_contains_ci, translate_page_bubbles, TranslateBubbleInput};
use crate::ai::translation_mode::TranslationMode;
use crate::db::models_pipeline::GlossaryTermItem;

fn term(source: &str, target: &str, dnt: bool) -> GlossaryTermItem {
    GlossaryTermItem {
        id: format!("t-{source}"),
        book_id: Some("b".into()),
        source_term: source.into(),
        target_term: target.into(),
        is_do_not_translate: dnt,
        note: None,
        updated_at: String::new(),
    }
}

fn ok_resp(json_str: &str) -> (u16, Option<u64>, String, u64) {
    (
        200,
        None,
        serde_json::json!({"choices":[{"message":{"content":json_str}}]}).to_string(),
        0,
    )
}

#[test]
fn ascii_word_boundary_prevents_glued_and_substring_false_positives() {
    assert!(!term_contains_ci(
        "YOOCHERRYOKAY.THANKSFORCOMINGFORME.GOODNIGHT!^^^11",
        "CHERRY"
    ));
    assert!(!term_contains_ci("stony silence", "TONY"));
    assert!(term_contains_ci("stony Tony!", "TONY"));
    assert!(term_contains_ci("YOU TOO, CHERRY!", "CHERRY"));
    assert!(term_contains_ci("Ch-CHERRY!!!", "CHERRY"));
    assert!(term_contains_ci("CHERRY's bag", "CHERRY"));
    assert!(term_contains_ci("柳Cherry", "CHERRY"));
    assert!(term_contains_ci("你也是，CHERRY！", "CHERRY"));
    assert!(term_contains_ci("太郎さんこんにちは", "太郎"));
}

#[test]
fn glued_ocr_with_dnt_term_does_not_retry_or_fail() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(&rt, Arc::new(|_, _| ok_resp(r#"{"15":"好的，谢谢你来接我，晚安！^^"}"#)));
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-local".into());
    let glossary = [term("CHERRY", "Cherry", true)];
    let bubbles = [TranslateBubbleInput {
        id: "r15".into(),
        index: 15,
        source_text: "YOOCHERRYOKAY.THANKSFORCOMINGFORME.GOODNIGHT!^^^11".into(),
    }];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert!(out.missing_indices.is_empty());
    assert_eq!(out.translations["r15"], "好的，谢谢你来接我，晚安！^^");
    assert_eq!(log.lock().unwrap().len(), 1, "粘连 OCR 不应误命中禁翻词或触发补正");
}

#[test]
fn genuine_dnt_violation_is_fixed_by_targeted_retry() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 => ok_resp(r#"{"0":"普通句","1":"雪莉去哪了？"}"#),
            _ => ok_resp(r#"{"1":"Cherry去哪了？"}"#),
        }),
    );
    let mut cfg = llm(url);
    cfg.provider_id = Some("basalt-local".into());
    let glossary = [
        term("YOO CHERRY", "柳Cherry", false),
        term("CHERRY", "Cherry", true),
    ];
    let bubbles = [
        TranslateBubbleInput { id: "b0".into(), index: 0, source_text: "Hello".into() },
        TranslateBubbleInput { id: "b1".into(), index: 1, source_text: "Where is YOO CHERRY?".into() },
    ];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert!(out.missing_indices.is_empty());
    assert_eq!(out.translations["b0"], "普通句");
    assert_eq!(out.translations["b1"], "Cherry去哪了？");
    let reqs = log.lock().unwrap();
    assert_eq!(reqs.len(), 2, "应仅对违规气泡发一次定向补正");
    let retry_json: serde_json::Value = serde_json::from_str(&reqs[1]).unwrap();
    assert_eq!(retry_json["temperature"], serde_json::json!(0.0));
    assert_eq!(
        retry_json["response_format"]["json_schema"]["schema"]["required"],
        serde_json::json!(["1"])
    );
}

#[test]
fn polysemy_keeps_translation_without_fake_missing_and_skips_review_recheck() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 => ok_resp(r#"{"0":"樱花约会很棒。"}"#),
            1 => ok_resp(r#"{"0":"樱花约会很棒。"}"#),
            _ => ok_resp(r#"{"0":"樱花约会真不错。"}"#),
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = TranslationMode::TextReview;
    let glossary = [term("CHERRY", "Cherry", true)];
    let bubbles = [TranslateBubbleInput {
        id: "b0".into(),
        index: 0,
        source_text: "The cherry blossom date was great.".into(),
    }];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert!(out.missing_indices.is_empty(), "普通词义经补正后不得被删成漏翻");
    assert!(out.review_missing.is_empty(), "校对轮次不得因初稿已放行的普通词义失败");
    assert_eq!(out.translations["b0"], "樱花约会真不错。");
    assert_eq!(log.lock().unwrap().len(), 3, "初译1 + 补正1 + 校对1（校对不重复补正）");
}

#[test]
fn review_round_regression_falls_back_to_dnt_compliant_draft() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 => ok_resp(r#"{"0":"Cherry去哪了？"}"#),
            _ => ok_resp(r#"{"0":"雪莉去哪了？"}"#),
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = TranslationMode::TextReview;
    let glossary = [term("CHERRY", "Cherry", true)];
    let bubbles = [TranslateBubbleInput {
        id: "b0".into(),
        index: 0,
        source_text: "Where is CHERRY?".into(),
    }];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert!(out.missing_indices.is_empty());
    assert!(out.review_missing.is_empty());
    assert_eq!(out.translations["b0"], "Cherry去哪了？", "校对改坏禁翻词且补正失败时应保底回退初稿");
    assert_eq!(log.lock().unwrap().len(), 3, "初译1 + 校对1 + 校对补正1");
}

#[test]
fn longer_translatable_term_overrides_nested_dnt_term() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(&rt, Arc::new(|_, _| ok_resp(r#"{"0":"樱花约会"}"#)));
    let cfg = llm(url);
    let glossary = [
        term("CHERRY BLOSSOM", "樱花", false),
        term("CHERRY", "Cherry", true),
    ];
    let bubbles = [TranslateBubbleInput {
        id: "b0".into(),
        index: 0,
        source_text: "The cherry blossom date".into(),
    }];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert!(out.missing_indices.is_empty());
    assert_eq!(out.translations["b0"], "樱花约会");
    assert_eq!(log.lock().unwrap().len(), 1, "更长非禁翻词覆盖后不应触发禁翻补正");
}

#[test]
fn mask_term_respects_boundaries_and_multi_dnt_review_catches_regression() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    // 1) RED CHERRY 不得误抹 BRED CHERRY，因此第二处独立 CHERRY 仍须触发补正
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 => ok_resp(r#"{"0":"红樱桃和面包樱桃"}"#),
            _ => ok_resp(r#"{"0":"红樱桃和培育Cherry"}"#),
        }),
    );
    let cfg = llm(url);
    let glossary = [
        term("RED CHERRY", "红樱桃", false),
        term("CHERRY", "Cherry", true),
    ];
    let bubbles = [TranslateBubbleInput {
        id: "b0".into(),
        index: 0,
        source_text: "RED CHERRY AND BRED CHERRY".into(),
    }];
    let client = crate::security::endpoint::client_for_url(&cfg.base_url).unwrap();
    let out = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client, &cfg, &tpl(), &glossary, &[], &bubbles, None).await },
        ))
        .unwrap();
    assert_eq!(out.translations["b0"], "红樱桃和培育Cherry");
    let reqs = log.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let retry_json: serde_json::Value = serde_json::from_str(&reqs[1]).unwrap();
    assert!(
        !retry_json["messages"][0]["content"].as_str().unwrap().contains("【禁翻词补正】"),
        "补正提示不应重复拼接到 system"
    );
    assert!(retry_json["messages"][1]["content"].as_str().unwrap().contains("【禁翻词补正】"));

    // 2) 多禁翻词同框：初稿放行普通词 cherry 但保留了 Tony；校对改坏 Tony 必须被拦截并回退
    let (url2, log2) = spawn_mock(
        &rt,
        Arc::new(|i, _| match i {
            0 | 1 => ok_resp(r#"{"0":"Tony喜欢樱花！"}"#),
            _ => ok_resp(r#"{"0":"托尼喜欢樱花！"}"#),
        }),
    );
    let mut cfg2 = llm(url2);
    cfg2.mode = TranslationMode::VisionReview;
    let glossary2 = [term("TONY", "Tony", true), term("CHERRY", "Cherry", true)];
    let bubbles2 = [TranslateBubbleInput {
        id: "b0".into(),
        index: 0,
        source_text: "Tony loves cherry blossom!".into(),
    }];
    let img = image::RgbImage::from_pixel(32, 32, image::Rgb([255, 255, 255]));
    let client2 = crate::security::endpoint::client_for_url(&cfg2.base_url).unwrap();
    let out2 = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(
            Arc::new(AtomicBool::new(false)),
            async { translate_page_bubbles(&client2, &cfg2, &tpl(), &glossary2, &[], &bubbles2, Some(&img)).await },
        ))
        .unwrap();
    assert!(out2.missing_indices.is_empty() && out2.review_missing.is_empty());
    assert_eq!(out2.translations["b0"], "Tony喜欢樱花！", "校对改坏 Tony 时不得被初稿放行的 cherry 掩盖");
    let reqs2 = log2.lock().unwrap();
    assert_eq!(reqs2.len(), 4, "初译1 + 初译补正1 + 校对1 + 校对补正1");
    let v_retry: serde_json::Value = serde_json::from_str(&reqs2[3]).unwrap();
    let user_text = v_retry["messages"][1]["content"][0]["text"].as_str().unwrap();
    assert!(user_text.contains("TONY") && !user_text.contains("禁翻词：CHERRY"));
}
