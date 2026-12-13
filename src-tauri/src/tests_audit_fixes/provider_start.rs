use super::pipeline_support::*;
use crate::{ai::llm_autostart::prepare, commands::vision::run_vision_test, db::repo_settings};
use serde_json::json;
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn offline_probe_and_vision_use_the_selected_launch_command() {
    let (_root, db, _, _) = setup_book("offline-launch", &["A"]);
    let state = crate::tests_final_audit_r7_misc::app_state(&db);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    drop(listener);
    repo_settings::set_setting(
        &db,
        "translation.providers".into(),
        json!([
            {"provider_id":"other","base_url":url,"name":"other","model":"m","launch_command":"other.invalid"},
            {"provider_id":"test","base_url":url,"name":"test","model":"m","launch_command":"selected.invalid"}
        ]),
    )
    .unwrap();
    let mut cfg = llm(url.clone());
    cfg.provider_id = Some("test".into());
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(
            crate::security::endpoint::TEST_APPROVAL.scope(Arc::new(AtomicBool::new(false)), async {
                for msg in [
                    prepare(&db, &cfg).await.err().unwrap().to_string(),
                    run_vision_test(&state, "test".into(), url, "m".into())
                        .await
                        .err()
                        .unwrap()
                        .to_string(),
                ] {
                    assert!(msg.contains("selected.invalid"), "{msg}");
                }
            }),
        );
}

#[test]
fn verified_only_after_correct_image_answer_and_never_grants_permission() {
    use base64::Engine;
    let (_root, db, _, _) = setup_book("vision-probe", &["A"]);
    let state = crate::tests_final_audit_r7_misc::app_state(&db);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (url, log) = spawn_mock(
        &rt,
        Arc::new(|i, body| {
            let request: serde_json::Value = serde_json::from_str(body).unwrap();
            let data = request["messages"][0]["content"][1]["image_url"]["url"]
                .as_str()
                .unwrap();
            let jpg = base64::engine::general_purpose::STANDARD
                .decode(data.split_once(',').unwrap().1)
                .unwrap();
            let img = image::load_from_memory(&jpg).unwrap().to_rgb8();
            assert_eq!(img.dimensions(), (600, 100));
            let answer = (0..6)
                .map(|n| {
                    let [r, g, b] = img.get_pixel(n * 100 + 50, 50).0;
                    if r > 150 && g > 150 {
                        "Y"
                    } else if r > 150 {
                        "R"
                    } else if g > 150 {
                        "G"
                    } else if b > 150 {
                        "B"
                    } else {
                        panic!()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let result = if i == 0 { "OK".into() } else { answer };
            (
                200,
                None,
                json!({"choices":[{"message":{"content":result}}]}).to_string(),
                0,
            )
        }),
    );
    repo_settings::set_setting(
        &db,
        "translation.providers".into(),
        json!([
            {"provider_id":"test","base_url":url,"name":"test","model":"m","vlm_enabled":false}
        ]),
    )
    .unwrap();
    rt.block_on(
        crate::security::endpoint::TEST_APPROVAL.scope(Arc::new(AtomicBool::new(false)), async {
            let run = || run_vision_test(&state, "test".into(), url.clone(), "m".into());
            assert!(run().await.is_err());
            let rows = run().await.unwrap();
            assert_eq!(rows[0].capability, crate::ai::translation_mode::Capability::Verified);
            assert!(!rows[0].vlm_enabled);
        }),
    );
    assert_eq!(log.lock().unwrap().len(), 2);
}

#[test]
#[ignore = "需要显式指定本机测试服务和启动命令，只发送随机色块"]
fn live_local_color_probe() {
    use crate::ai::{
        llm_process,
        provider_probe::{fetch_provider_model_ids, probe_provider_connection},
    };
    let url = std::env::var("NM_TEST_ORIGIN").unwrap();
    let id = std::env::var("NM_TEST_PROVIDER").unwrap();
    let model = std::env::var("NM_TEST_MODEL").unwrap();
    let command = std::env::var("NM_TEST_LAUNCH").unwrap();
    assert!(crate::security::endpoint::is_loopback_url(&url));
    let (_root, db, _, _) = setup_book("color-probe", &["A"]);
    let state = crate::tests_final_audit_r7_misc::app_state(&db);
    repo_settings::set_setting(
        &db,
        "translation.providers".into(),
        json!([{
            "provider_id":id,"base_url":url,"name":"local","model":model,
            "vlm_enabled":false,"launch_command":command,"disable_thinking":true
        }]),
    )
    .unwrap();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            println!("test service cleanup {:?}", llm_process::kill_spawned_children());
        }
    }
    let _cleanup = Cleanup;
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        println!("{}", probe_provider_connection(&db, &id).await.unwrap());
        println!("model IDs {:?}", fetch_provider_model_ids(&db, &id).await.unwrap());
        let rows = run_vision_test(&state, id, url, model).await.unwrap();
        assert_eq!(rows[0].capability, crate::ai::translation_mode::Capability::Verified);
        assert!(!rows[0].vlm_enabled);
        println!("color verification passed");
    });
}
