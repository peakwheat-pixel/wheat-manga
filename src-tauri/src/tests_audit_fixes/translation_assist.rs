use super::pipeline_support::*;
use crate::commands::{
    assistance::{apply, run, Task},
    provider_store::retry_inpaint_only,
};
use crate::db::{repo_regions::list_page_regions, repo_settings};
use serde_json::json;
use std::sync::{atomic::AtomicBool, Arc, RwLock};

#[test]
fn review_is_preview_only_and_fill_uses_only_the_missing_id() {
    let (_root, db, bid, pid) = setup_book("assist-chain", &["人工原文", "缺失原文", "锁定原文"]);
    let rows = list_page_regions(&db, &pid).unwrap();
    db.write(move |c| {
        c.execute(
            "UPDATE regions SET translated_text='人工译文',manual_edited=1 WHERE id=?1",
            [&rows[0].id],
        )?;
        c.execute("UPDATE regions SET translation_locked=1 WHERE id=?1", [&rows[2].id])?;
        Ok(())
    })
    .unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, _| {
            let text = if i == 0 {
                r#"{"0":"校对建议"}"#
            } else {
                r#"{"1":"补译"}"#
            };
            (
                200,
                None,
                json!({"choices":[{"message":{"content":text}}]}).to_string(),
                0,
            )
        }),
    );
    let provider =
        json!({"provider_id":"fixture","name":"fixture","base_url":url,"model":"m","mode":"text","vlm_enabled":false});
    repo_settings::set_setting(&db, "translation.providers".into(), json!([provider])).unwrap();
    let template = repo_settings::list_prompt_templates(&db).unwrap()[0].id.clone();
    let state = crate::state::AppState {
        db: db.clone(),
        model_registry: Arc::new(RwLock::new(vec![])),
        pipeline_cancel: Arc::new(AtomicBool::new(false)),
        pipeline_lock: Arc::new(tokio::sync::Mutex::new(())),
        pipeline_lock_holder: Arc::new(RwLock::new(None)),
        export_manager: Arc::new(crate::export::ExportManager::new()),
        engine_hub: Arc::new(crate::ai::engine_hub::EngineHub::new()),
    };
    let call = |task| {
        run(
            &state,
            bid.clone(),
            vec![pid.clone()],
            None,
            task,
            "fixture".into(),
            template.clone(),
            Some(serde_json::from_value(provider.clone()).unwrap()),
        )
    };
    rt.block_on(
        crate::security::endpoint::TEST_APPROVAL.scope(Arc::new(AtomicBool::new(false)), async {
            let result = serde_json::to_value(call(Task::Review).await.unwrap()).unwrap();
            assert_eq!(result["changes"][0]["manual"], true);
            assert_eq!(result["skipped"], 2);
            assert_eq!(list_page_regions(&db, &pid).unwrap()[0].translated_text, "人工译文");
            assert_eq!(
                apply(&db, serde_json::from_value(result["changes"].clone()).unwrap()).unwrap(),
                1
            );
            let report = serde_json::to_value(call(Task::Fill).await.unwrap()).unwrap();
            assert_eq!(report["saved"], 1);
            let rows = list_page_regions(&db, &pid).unwrap();
            assert_eq!(rows[0].translated_text, "校对建议");
            assert_eq!(rows[1].translated_text, "补译");
            assert_eq!(rows[2].translated_text, "");
        }),
    );
    let requests = log.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].contains("人工译文") && !requests[0].contains("缺失原文"));
    assert!(requests[1].contains("[1] 缺失原文") && !requests[1].contains("人工原文"));
    assert!(requests
        .iter()
        .all(|s| !s.contains("image_url") && !s.contains("锁定原文")));
}

#[test]
fn only_inpaint_retry_is_independent_from_model_settings() {
    let (_root, db, bid, _) = setup_book("paint-retry", &["A"]);
    db.write(|c| {
        c.execute(
            "UPDATE pages SET status='failed',translate_status='done',inpaint_status='failed',error_stage='inpaint'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(retry_inpaint_only(&db, &bid).unwrap());
    db.write(|c| {
        c.execute(
            "UPDATE regions SET style_json=json_object('translation_pending',json('true'))",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(!retry_inpaint_only(&db, &bid).unwrap());
}
