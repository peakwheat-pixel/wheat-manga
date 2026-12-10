use serde_json::json;

use crate::ai::detector_bbox::expand_region_bbox;
use crate::commands::settings_validation::{validate_setting_key, validate_setting_value};
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_settings::{get_all_settings, set_setting};
use crate::db::typeset_defaults::read_typeset_defaults;
use crate::media::font_meta::{parse_font_family_from_bytes, read_font_family_name};
use crate::media::importer::import_folder;
use crate::pipeline::auto_glossary::should_run_auto_glossary;
use crate::tests_final_audit::tmp_fa;
use image::{Rgb, RgbImage};
use std::fs;

#[test]
fn test_p0_new_setting_keys_and_validation() {
    for key in [
        "typeset.auto_font_enabled",
        "typeset.narration_font_family",
        "typeset.sfx_font_family",
        "typeset.auto_font_size",
        "typeset.font_size_offset",
        "typeset.default_stroke_enabled",
        "typeset.auto_bold",
        "glossary.auto_extract_on_book_run",
    ] {
        assert!(validate_setting_key(key).is_ok(), "应允许新增设置键 {key}");
    }

    assert!(validate_setting_value("typeset.font_size_offset", &json!(6)).is_ok());
    assert!(validate_setting_value("typeset.font_size_offset", &json!(-12)).is_ok());
    assert!(validate_setting_value("typeset.font_size_offset", &json!(25)).is_err());
    assert!(validate_setting_value("typeset.auto_font_enabled", &json!("yes")).is_err());
    assert!(validate_setting_value("glossary.auto_extract_on_book_run", &json!(false)).is_ok());
}

#[test]
fn test_p0_expand_region_bbox_contains_text_and_respects_bubble() {
    let text = [0.20_f32, 0.25, 0.06, 0.12];
    let bubble = [0.15_f32, 0.20, 0.18, 0.26];
    let solo = expand_region_bbox(text, Some(bubble), true);
    assert!(solo[0] <= text[0] && solo[1] <= text[1]);
    assert!(solo[0] + solo[2] >= text[0] + text[2] - 1e-6);
    assert!(solo[1] + solo[3] >= text[1] + text[3] - 1e-6);
    assert!(solo[2] * solo[3] > text[2] * text[3], "独框气泡应放大排版面积");

    let multi = expand_region_bbox(text, Some(bubble), false);
    assert!(multi[0] >= bubble[0] && multi[1] >= bubble[1]);
    assert!(multi[0] + multi[2] <= bubble[0] + bubble[2] + 1e-6);
}

#[test]
fn test_p0_font_meta_invalid_bytes_safe_none() {
    assert!(parse_font_family_from_bytes(&[]).is_none());
    assert!(parse_font_family_from_bytes(b"NOT_A_FONT_FILE").is_none());
}

#[test]
fn test_p0_font_meta_reads_large_offset_name_table() {
    let (_root, _paths, _db) = tmp_fa("p0-font-meta-large");
    let font_path = _root.join("big-comic.ttf");
    let utf16: Vec<u8> = "TestComicHei"
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let mut name_table = Vec::new();
    name_table.extend_from_slice(&0u16.to_be_bytes());
    name_table.extend_from_slice(&1u16.to_be_bytes());
    name_table.extend_from_slice(&18u16.to_be_bytes());
    name_table.extend_from_slice(&3u16.to_be_bytes()); // pid=3
    name_table.extend_from_slice(&1u16.to_be_bytes()); // eid=1
    name_table.extend_from_slice(&0x0409u16.to_be_bytes());
    name_table.extend_from_slice(&1u16.to_be_bytes()); // nid=1
    name_table.extend_from_slice(&(utf16.len() as u16).to_be_bytes());
    name_table.extend_from_slice(&0u16.to_be_bytes());
    name_table.extend_from_slice(&utf16);

    let name_off: u32 = 320 * 1024;
    let mut buf = vec![0u8; name_off as usize + name_table.len()];
    buf[0..4].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
    buf[4..6].copy_from_slice(&1u16.to_be_bytes());
    buf[12..16].copy_from_slice(b"name");
    buf[20..24].copy_from_slice(&name_off.to_be_bytes());
    buf[24..28].copy_from_slice(&(name_table.len() as u32).to_be_bytes());
    buf[name_off as usize..].copy_from_slice(&name_table);

    fs::write(&font_path, &buf).unwrap();
    let parsed = read_font_family_name(&font_path);
    assert_eq!(parsed.as_deref(), Some("TestComicHei"));
}

#[test]
fn test_p0_expand_region_bbox_preserves_vertical_orientation() {
    // 横椭圆气泡内含单列竖排框，扩展后必须完整包含原框且保持竖排主方向（不变成 w > h * 1.15）
    let text = [0.22_f32, 0.22, 0.04, 0.13];
    let wide_bubble = [0.10_f32, 0.20, 0.28, 0.18];
    let out = expand_region_bbox(text, Some(wide_bubble), true);
    assert!(out[0] <= text[0] && out[1] <= text[1]);
    assert!(out[0] + out[2] >= text[0] + text[2] - 1e-6);
    assert!(out[1] + out[3] >= text[1] + text[3] - 1e-6);
    assert!(out[2] <= out[3] * 1.06, "单列竖排气泡扩框后不应反转为横排: {out:?}");
}

#[test]
fn test_p0_default_stroke_and_auto_glossary_guard() {
    let (_root, _paths, db) = tmp_fa("p0-typeset-auto");
    let defaults = db.read(|c| Ok(read_typeset_defaults(c))).unwrap();
    assert_eq!(defaults.line_height, 1.15);
    assert_eq!(defaults.stroke_width, 3.0);
    assert_eq!(defaults.stroke_color.as_deref(), Some("#ffffff"));

    let settings = get_all_settings(&db).unwrap();
    assert_eq!(settings.get("typeset.auto_font_enabled"), Some(&json!(true)));
    assert_eq!(settings.get("glossary.auto_extract_on_book_run"), Some(&json!(true)));

    let src = _root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(64, 64, Rgb([255, 255, 255])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let pid = list_pages(&db, &book.id).unwrap()[0].id.clone();

    // 少于 6 行不触发自动术语提取
    let inserts: Vec<DetectedRegionInsert> = (0..3)
        .map(|i| DetectedRegionInsert {
            sort_order: i,
            panel_index: None,
            bbox_x: 0.1,
            bbox_y: 0.1 + (i as f64) * 0.2,
            bbox_w: 0.2,
            bbox_h: 0.1,
            polygon_json: None,
            in_bubble: true,
            is_sfx: false,
            writing_mode: "vertical".into(),
        })
        .collect();
    replace_unlocked_regions(&db, pid, inserts).unwrap();
    assert!(!should_run_auto_glossary(&db, &book.id).unwrap());

    set_setting(&db, "glossary.auto_extract_on_book_run".into(), json!(false)).unwrap();
    assert!(!should_run_auto_glossary(&db, &book.id).unwrap());
}

#[test]
fn test_p1_workbench_default_prefs_whitelist_and_defaults() {
    for key in [
        "workbench.default_view_mode",
        "workbench.default_compare_mode",
        "workbench.default_show_text",
        "workbench.default_show_boxes",
        "workbench.default_show_issues",
    ] {
        assert!(validate_setting_key(key).is_ok(), "应允许工作台默认设置键 {key}");
    }
    assert!(validate_setting_value("workbench.default_view_mode", &json!("raw")).is_ok());
    assert!(validate_setting_value("workbench.default_view_mode", &json!("bad")).is_err());
    assert!(validate_setting_value("workbench.default_compare_mode", &json!("side_by_side")).is_ok());
    assert!(validate_setting_value("workbench.default_compare_mode", &json!("grid")).is_err());
    assert!(validate_setting_value("workbench.default_show_text", &json!("true")).is_err());

    let (_root, _paths, db) = tmp_fa("p1-wb-prefs");
    let settings = get_all_settings(&db).unwrap();
    assert_eq!(settings.get("workbench.default_view_mode"), Some(&json!("clean")));
    assert_eq!(settings.get("workbench.default_compare_mode"), Some(&json!("single")));
    assert_eq!(settings.get("workbench.default_show_text"), Some(&json!(true)));
    assert_eq!(settings.get("workbench.default_show_boxes"), Some(&json!(true)));
    assert_eq!(settings.get("workbench.default_show_issues"), Some(&json!(true)));
}
