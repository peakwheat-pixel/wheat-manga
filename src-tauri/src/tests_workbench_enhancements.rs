use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::ai::vram_residency::{get_vram_residency_status, set_local_llm_activity_for_test};
use crate::commands::settings::save_setting_validated;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::create_region;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::orchestrator::select_target_pages;
use crate::pipeline::page_stages::OnlyBranch;
use crate::pipeline::retypeset::apply_typeset_to_page;
use crate::security::endpoint::{client_for_url, describe_reqwest_error, is_loopback_url};

struct DummyDet;
impl DetectorEngine for DummyDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok(Vec::new())
    }
}

#[test]
fn test_new_typeset_setting_keys_validation() {
    let root = crate::tests::TempDirGuard::new("nmv2-set-val");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();

    save_setting_validated(&db, "typeset.box_padding_px".into(), serde_json::json!(12)).unwrap();
    save_setting_validated(&db, "typeset.box_padding_px".into(), serde_json::json!(-20)).unwrap();
    assert!(save_setting_validated(&db, "typeset.box_padding_px".into(), serde_json::json!(100)).is_err());

    save_setting_validated(&db, "typeset.default_font_size".into(), serde_json::json!(28)).unwrap();
    assert!(save_setting_validated(&db, "typeset.default_font_size".into(), serde_json::json!(2)).is_err());

    save_setting_validated(&db, "typeset.default_writing_mode".into(), serde_json::json!("vertical")).unwrap();
    assert!(save_setting_validated(&db, "typeset.default_writing_mode".into(), serde_json::json!("diagonal")).is_err());

    save_setting_validated(&db, "typeset.default_block_align".into(), serde_json::json!("end")).unwrap();
    assert!(save_setting_validated(&db, "typeset.default_block_align".into(), serde_json::json!("justify")).is_err());

    save_setting_validated(&db, "typeset.auto_text_color".into(), serde_json::json!(false)).unwrap();
    save_setting_validated(&db, "typeset.default_text_color".into(), serde_json::json!("#112233")).unwrap();
    assert!(save_setting_validated(&db, "typeset.default_text_color".into(), serde_json::json!("red")).is_err());

    save_setting_validated(&db, "translation.active_template_id".into(), serde_json::json!("builtin-ja-casual")).unwrap();
}

#[test]
fn test_retypeset_applies_settings_and_respects_locks() {
    let root = crate::tests::TempDirGuard::new("nmv2-retypeset");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(100, 140, Rgb([220, 220, 220])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.3,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let locked = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.5, bbox_y: 0.5, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("原".into()), translated_text: Some("锁".into()),
    }).unwrap();
    db.write({
        let lid = locked.id.clone();
        move |c| { c.execute("UPDATE regions SET region_locked = 1 WHERE id = ?1", [lid])?; Ok(()) }
    }).unwrap();

    save_setting_validated(&db, "typeset.auto_font_size".into(), serde_json::json!(false)).unwrap();
    save_setting_validated(&db, "typeset.default_font_size".into(), serde_json::json!(32)).unwrap();
    save_setting_validated(&db, "typeset.default_writing_mode".into(), serde_json::json!("horizontal")).unwrap();
    save_setting_validated(&db, "typeset.default_block_align".into(), serde_json::json!("start")).unwrap();
    save_setting_validated(&db, "typeset.auto_text_color".into(), serde_json::json!(false)).unwrap();
    save_setting_validated(&db, "typeset.default_text_color".into(), serde_json::json!("#123456")).unwrap();

    let updated = apply_typeset_to_page(&db, &page.id, true).unwrap();
    assert_eq!(updated, 1, "应仅更新未锁定气泡");

    let after = list_page_regions(&db, &page.id).unwrap();
    let r0 = after.iter().find(|r| r.id == regs[0].id).unwrap();
    let r_locked = after.iter().find(|r| r.id == locked.id).unwrap();
    assert_eq!(r0.font_size, Some(32.0));
    assert_eq!(r0.writing_mode, "horizontal");
    assert_eq!(r0.text_color, "#123456");
    assert!(r0.style_json.contains("\"block_align\":\"start\""));
    assert_eq!(r_locked.writing_mode, "vertical", "框锁气泡不得被重排版覆盖");
}

#[test]
fn test_select_target_pages_branch_includes_done_and_vram_status() {
    let root = crate::tests::TempDirGuard::new("nmv2-branch-sel");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(40, 40, Rgb([200, 200, 200])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    db.write(|c| { c.execute("UPDATE pages SET status = 'done'", [])?; Ok(()) }).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();

    let (full_inc, skipped) = select_target_pages(&pages, None, false, None, None);
    assert_eq!((full_inc.len(), skipped), (0, 1), "完整模式跳过已完成页");
    let (retypeset_all, rt_skipped) = select_target_pages(&pages, None, false, None, Some(OnlyBranch::Retypeset));
    assert_eq!((retypeset_all.len(), rt_skipped), (1, 0), "重新排版模式不应跳过已完成页");

    let hub = EngineHub::new();
    hub.seed_mock_engines(Some("det"), Some(Arc::new(DummyDet)), None, None, None, None);
    hub.set_last_activity_for_test(Some(Instant::now() - Duration::from_secs(30)));
    set_local_llm_activity_for_test("http://127.0.0.1:8080", Some("Qwen4"), Instant::now());
    let status = get_vram_residency_status(&db, &hub);
    assert!(status.visual_loaded);
    assert_eq!(status.active_visual_slot.as_deref(), Some("detector"));
    assert!(status.local_llm_origins.iter().any(|o| o == "http://127.0.0.1:8080"));
    assert!(status.remaining_secs.is_some_and(|s| s <= 300));
    crate::ai::vram_residency::clear_local_llm_activity("http://127.0.0.1:8080");
}

#[test]
fn test_loopback_detection_and_connection_error_diagnostic() {
    assert!(is_loopback_url("http://127.0.0.1:8080/v1"));
    assert!(is_loopback_url("http://localhost:11434/v1"));
    assert!(!is_loopback_url("https://api.openai.com/v1"));

    let rt = tokio::runtime::Runtime::new().unwrap();
    let port = rt.block_on(async {
        let lis = TcpListener::bind("127.0.0.1:0").await.unwrap();
        lis.local_addr().unwrap().port()
    });
    let base = format!("http://127.0.0.1:{port}/v1");
    let cli = client_for_url(&base).unwrap();
    let err = rt.block_on(cli.get(format!("{base}/models")).send()).unwrap_err();
    let desc = describe_reqwest_error(&err, &base, &[]);
    assert!(desc.contains("无法连接到本机服务") || desc.contains("连接本机服务"), "意外诊断文本: {desc}");
}
