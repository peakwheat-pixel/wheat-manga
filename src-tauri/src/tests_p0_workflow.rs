use std::fs;
use std::sync::Arc;

use image::RgbImage;

use crate::ai::provider_probe::parse_provider_models_json;
use crate::ai::traits::{ImageBuffer, OcrEngine};
use crate::commands::settings::validate_setting_key;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{
    batch_update_region_ocr_color, replace_unlocked_regions, DetectedRegionInsert,
};
use crate::db::repo_settings::set_setting;
use crate::db::repo_workbench::{create_region, set_page_locked};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::region_ocr::ocr_single_region_with;

struct MockOcr(String);

impl OcrEngine for MockOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _lang: &str) -> AppResult<Vec<String>> {
        Ok(vec![self.0.clone(); crops.len()])
    }
}

fn setup_test_db(name: &str) -> (crate::tests::TempDirGuard, Arc<DbManager>, String) {
    let root = crate::tests::TempDirGuard::new(&format!("nmv2-p0-{name}"));
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(120, 160, image::Rgb([245, 245, 245])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    (root, db, page.id)
}

#[test]
fn test_typeset_default_setting_keys_and_region_creation() {
    for k in [
        "typeset.default_font_family",
        "typeset.default_line_height",
        "typeset.default_stroke_width",
        "typeset.default_stroke_color",
        "typeset.default_text_align",
    ] {
        assert!(validate_setting_key(k).is_ok(), "应允许设置键 {k}");
    }

    let (_root, db, page_id) = setup_test_db("defaults");
    set_setting(&db, "typeset.default_font_family".into(), serde_json::json!("SimHei")).unwrap();
    set_setting(&db, "typeset.default_line_height".into(), serde_json::json!(1.45)).unwrap();
    set_setting(&db, "typeset.default_stroke_width".into(), serde_json::json!(2.5)).unwrap();
    set_setting(&db, "typeset.default_stroke_color".into(), serde_json::json!("#112233")).unwrap();
    set_setting(&db, "typeset.default_text_align".into(), serde_json::json!("start")).unwrap();

    let manual = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(),
        bbox_x: 0.1,
        bbox_y: 0.1,
        bbox_w: 0.3,
        bbox_h: 0.2,
        in_bubble: true,
        is_sfx: false,
        writing_mode: "vertical".into(),
        source_text: None,
        translated_text: None,
    }).unwrap();
    assert_eq!(manual.font_family.as_deref(), Some("SimHei"));
    assert!((manual.line_height - 1.45).abs() < 1e-6);
    assert!((manual.stroke_width - 2.5).abs() < 1e-6);
    assert_eq!(manual.stroke_color.as_deref(), Some("#112233"));
    assert_eq!(manual.text_align, "start");

    let pipe_regions = replace_unlocked_regions(
        &db,
        page_id,
        vec![DetectedRegionInsert {
            sort_order: 0,
            panel_index: None,
            bbox_x: 0.5,
            bbox_y: 0.5,
            bbox_w: 0.3,
            bbox_h: 0.2,
            polygon_json: None,
            in_bubble: true,
            is_sfx: false,
            writing_mode: "horizontal".into(),
        }],
    ).unwrap();
    let det = pipe_regions.iter().find(|r| (r.bbox_x - 0.5).abs() < 1e-4).unwrap();
    assert_eq!(det.font_family.as_deref(), Some("SimHei"));
    assert!((det.line_height - 1.45).abs() < 1e-6);
    assert!((det.stroke_width - 2.5).abs() < 1e-6);
    assert_eq!(det.stroke_color.as_deref(), Some("#112233"));
    assert_eq!(det.text_align, "start");

    // 颜色采样未检测到描边色（None）时，应保留全局默认描边色
    batch_update_region_ocr_color(
        &db,
        vec![(det.id.clone(), "原文".into(), "#000000".into(), None, Some("#ffffff".into()), 18.0, "horizontal".into())],
    ).unwrap();
    let after_ocr = crate::db::repo_regions::get_region(&db, &det.id).unwrap().unwrap();
    assert_eq!(after_ocr.stroke_color.as_deref(), Some("#112233"));
}

#[test]
fn test_ocr_single_region_writes_source_and_respects_locks() {
    let (_root, db, page_id) = setup_test_db("ocr");
    let r = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(),
        bbox_x: 0.1,
        bbox_y: 0.1,
        bbox_w: 0.4,
        bbox_h: 0.3,
        in_bubble: true,
        is_sfx: false,
        writing_mode: "vertical".into(),
        source_text: None,
        translated_text: None,
    }).unwrap();
    db.write({
        let rid = r.id.clone();
        move |conn| {
            conn.execute(
                "UPDATE regions SET style_json = '{\"ocr_failed\":true}' WHERE id = ?1",
                rusqlite::params![rid],
            )?;
            Ok(())
        }
    }).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let updated = rt
        .block_on(ocr_single_region_with(&db, &r.id, |_| Ok(Arc::new(MockOcr("おはよう".into())))))
        .unwrap();
    assert_eq!(updated.source_text, "おはよう");
    assert!(!updated.style_json.contains("ocr_failed"));

    // 整页锁定时禁止写入
    set_page_locked(&db, page_id.clone(), true).unwrap();
    assert!(rt
        .block_on(ocr_single_region_with(&db, &r.id, |_| Ok(Arc::new(MockOcr("ダメ".into())))))
        .is_err());
    set_page_locked(&db, page_id, false).unwrap();

    // 框锁时禁止写入
    db.write({
        let rid = r.id.clone();
        move |conn| {
            conn.execute("UPDATE regions SET region_locked = 1 WHERE id = ?1", rusqlite::params![rid])?;
            Ok(())
        }
    }).unwrap();
    assert!(rt
        .block_on(ocr_single_region_with(&db, &r.id, |_| Ok(Arc::new(MockOcr("ダメ".into())))))
        .is_err());
}

#[test]
fn test_parse_provider_models_json_supports_openai_and_ollama() {
    let openai = r#"{"object":"list","data":[{"id":"gpt-4o"},{"id":"deepseek-chat"},{"id":"gpt-4o"}]}"#;
    assert_eq!(
        parse_provider_models_json(openai).unwrap(),
        vec!["deepseek-chat".to_string(), "gpt-4o".to_string()]
    );

    let ollama = r#"{"models":[{"name":"qwen3.5:9b"},{"name":"gemma3:12b"}]}"#;
    assert_eq!(
        parse_provider_models_json(ollama).unwrap(),
        vec!["gemma3:12b".to_string(), "qwen3.5:9b".to_string()]
    );
}
