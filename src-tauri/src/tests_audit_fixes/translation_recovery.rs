use super::pipeline_support::*;
use crate::ai::{engine_hub::EngineHub, translation_mode::TranslationMode::*};
use crate::db::{repo_regions::list_page_regions, repo_settings};
use crate::pipeline::translation_job::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[test]
fn canceled_review_preserves_draft_and_skips_locked() {
    let (_root, db, bid, pid) = setup_book("review-cancel", &["A", "B"]);
    let locked = list_page_regions(&db, &pid).unwrap()[1].id.clone();
    db.write(move |c| {
        c.execute(
            "UPDATE regions SET translation_locked=1,translated_text='锁定' WHERE id=?1",
            [locked],
        )?;
        Ok(())
    })
    .unwrap();
    mark_translate_resume(&db, &bid, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(move |i, _| {
            if i > 0 {
                flag.store(true, Ordering::Relaxed);
            }
            (200, None, TRANSLATED.into(), if i > 0 { 3000 } else { 0 })
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = TextReview;
    let summary = run_staggered(&rt, &db, &Arc::new(EngineHub::new()), &cancel, &bid, &cfg).0;
    assert!(summary.canceled);
    assert_eq!(log.lock().unwrap().len(), 2);
    let rows = list_page_regions(&db, &pid).unwrap();
    assert_eq!(rows[0].translated_text, "译文");
    assert!(pending(&rows[0]));
    assert_eq!(rows[1].translated_text, "锁定");
    assert_eq!(only_page(&db, &bid).inpaint_status, "done");
}

#[test]
fn single_vision_target_has_neighbors_and_does_not_write_them() {
    let (_root, db, bid, pid) = setup_book("single-vision", &["邻居", "目标"]);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    let ctx = rt.block_on(context(&db, &bid, &pid, Some(&rows[1].id))).unwrap();
    let (url, log) = spawn_mock(&rt, Arc::new(|_, _| (200, None, TRANSLATED.into(), 0)));
    let mut cfg = llm(url);
    cfg.mode = VisionReview;
    let raw = rt.block_on(read_image(&db, &pid)).unwrap();
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: Some(&raw),
        action: Action::Single,
    };
    rt.block_on(job.run(&[&rows[1]], &[0], &ctx)).unwrap();
    let requests = log.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for s in requests.iter() {
        assert!(s.contains("邻居") && s.contains("[0] 目标") && s.contains("image_url"));
    }
    let saved = list_page_regions(&db, &pid).unwrap();
    assert_eq!(saved[0].translated_text, "");
    assert_eq!(saved[1].translated_text, "译文");
}

#[test]
fn mode_persists_per_provider_and_legacy_never_expands_images() {
    use crate::commands::provider_store::update_preference;
    use crate::commands::settings::list_providers_from_db;
    let (_root, db, _, _) = setup_book("mode-prefs", &["A"]);
    repo_settings::set_setting(
        &db,
        "translation.providers".into(),
        serde_json::json!([
            {"name":"A","provider_id":"fixture-nm-a","base_url":"https://a.invalid/v1","model":"m","vlm_enabled":true},
            {"name":"B","provider_id":"fixture-nm-b","base_url":"https://b.invalid/v1","model":"n","vlm_enabled":false}
        ]),
    )
    .unwrap();
    repo_settings::set_setting(&db, "translation.high_quality".into(), true.into()).unwrap();
    let old = list_providers_from_db(&db).unwrap();
    assert_eq!(old[0].mode, TextReview);
    assert!(old[0].legacy_images);
    assert!(update_preference(&db, "fixture-nm-a", &old[0].base_url, "other", Some(Text), None).is_err());
    assert!(update_preference(&db, "fixture-nm-a", &old[0].base_url, "m", Some(VisionReview), None).is_err());
    update_preference(&db, "fixture-nm-a", &old[0].base_url, "m", Some(Text), None).unwrap();
    let paths = db.paths().clone();
    drop(db);
    let reopened = crate::db::DbManager::open(paths).unwrap();
    let saved = list_providers_from_db(&reopened).unwrap();
    assert_eq!(saved[0].mode, Text);
    assert_eq!(saved[1].mode, TextReview);
    assert!(!saved[1].vlm_enabled);
    use crate::commands::provider_store::verify_selection;
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(crate::security::endpoint::TEST_APPROVAL.scope(Arc::new(AtomicBool::new(true)), async {
        let selection = |p: &crate::db::models::ProviderConfig| serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
        let id = Some("fixture-nm-a");
        assert!(verify_selection(&reopened,id,Some(selection(&saved[0]))).is_ok());
        assert!(verify_selection(&reopened,id,Some(selection(&old[0]))).is_err());
        assert!(verify_selection(&reopened,id,None).is_err());
    }));
}

#[test]
fn late_response_never_overwrites_edit() {
    let (_root, db, _, pid) = setup_book("stale", &["原文"]);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    let (url, _log) = spawn_mock(&rt, Arc::new(|_, _| (200, None, TRANSLATED.into(), 0)));
    let cfg = llm(url);
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: None,
        action: Action::Translate,
    };
    db.write(|c| {
        c.execute("UPDATE regions SET manual_edited=1,translated_text='人工修订'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(rt.block_on(job.run(&[&rows[0]], &[0], &[])).is_err());
    assert_eq!(list_page_regions(&db, &pid).unwrap()[0].translated_text, "人工修订");
}

#[test]
fn failed_first_round_never_overwrites_and_review_keeps_partial_results() {
    let (_root, db, _, pid) = setup_book("http-errors", &["A", "B"]);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    let cases = [401, 403, 500, 400, 413, 422, 200];
    for status in cases {
        let (url, log) = spawn_mock(&rt, Arc::new(move |_, _| (status, None, "bad response".into(), 0)));
        let cfg = llm(url);
        let job = Job {
            db: &db,
            client: &reqwest::Client::new(),
            cfg: &cfg,
            template: &tpl(),
            glossary: &[],
            image: None,
            action: Action::Translate,
        };
        assert!(rt.block_on(job.run(&[&rows[0]], &[0], &[])).is_err());
        assert_eq!(log.lock().unwrap().len(), 1);
        assert!(list_page_regions(&db, &pid).unwrap()[0].translated_text.is_empty());
    }
    let (url, _) = spawn_mock(
        &rt,
        Arc::new(|i, _| {
            let content = if i == 0 {
                r#"{"0":"甲","1":"乙"}"#
            } else {
                r#"{"0":"改甲","1":""}"#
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
    cfg.mode = TextReview;
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: None,
        action: Action::Translate,
    };
    let out = rt.block_on(job.run(&[&rows[0], &rows[1]], &[0, 1], &[])).unwrap();
    assert_eq!(out.review_missing, [1]);
    let saved = list_page_regions(&db, &pid).unwrap();
    assert_eq!(saved[0].translated_text, "改甲");
    assert_eq!(saved[1].translated_text, "乙");
    assert!(pending(&saved[1]) && !pending(&saved[0]));
}

#[test]
fn revoked_before_review_prevents_next_request() {
    let (_root, db, _, pid) = setup_book("revoked-vision", &["原文"]);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    let allowed = Arc::new(AtomicBool::new(true));
    let revoke = allowed.clone();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(move |_, _| {
            revoke.store(false, Ordering::Relaxed);
            (200, None, TRANSLATED.into(), 0)
        }),
    );
    let mut cfg = llm(url);
    cfg.mode = VisionReview;
    cfg.provider_id = Some("synthetic".into());
    let raw = rt.block_on(read_image(&db, &pid)).unwrap();
    let job = Job {
        db: &db,
        client: &reqwest::Client::new(),
        cfg: &cfg,
        template: &tpl(),
        glossary: &[],
        image: Some(&raw),
        action: Action::Translate,
    };
    let result = rt
        .block_on(crate::security::endpoint::TEST_APPROVAL.scope(allowed, job.run(&[&rows[0]], &[0], &[])))
        .unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
    assert_eq!(result.review_missing, [0]);
    assert!(result.review_error.unwrap().contains("授权"));
    let saved = list_page_regions(&db, &pid).unwrap();
    assert_eq!(saved[0].translated_text, "译文");
    assert!(pending(&saved[0]));
}

#[test]
fn confirmed_ocr_preserves_translation_and_rejects_stale_preview() {
    let (_root, db, _, pid) = setup_book("ocr-confirm", &["旧原文"]);
    db.write(|c| {
        c.execute("UPDATE regions SET translated_text='人工译文',manual_edited=1", [])?;
        Ok(())
    })
    .unwrap();
    let row = list_page_regions(&db, &pid).unwrap().remove(0);
    let change = || {
        serde_json::from_value(serde_json::json!({
            "id":row.id,"version":row.updated_at,"before":"旧原文","after":"识别建议","page":1,"manual":true,"ocr":true
        }))
        .unwrap()
    };
    assert_eq!(crate::commands::assistance::apply(&db, vec![change()]).unwrap(), 1);
    assert!(crate::commands::assistance::apply(&db, vec![change()]).is_err());
    let saved = list_page_regions(&db, &pid).unwrap();
    assert_eq!(saved[0].source_text, "识别建议");
    assert_eq!(saved[0].translated_text, "人工译文");
}
