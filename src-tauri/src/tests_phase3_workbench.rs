use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use image::RgbImage;
use uuid::Uuid;

use crate::db::models_workbench::{
    CreateIssueMarkerInput, CreateRegionInput, MergeRegionsInput, UpdateIssueMarkerInput,
    UpdateRegionInput,
};
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_issues::{
    create_issue_marker, delete_issue_marker, list_issue_markers, update_issue_marker,
};
use crate::db::repo_workbench::{
    create_region, delete_regions, merge_regions, set_page_locked, sync_page_regions_snapshot,
    update_region,
};
use crate::db::DbManager;
use crate::media::fonts::read_custom_font_bytes;
use crate::media::importer::import_folder;

fn tmp_p3(name: &str) -> (PathBuf, AppPaths, Arc<DbManager>, String, String) {
    let root = std::env::temp_dir().join(format!("nmv2-p3-{name}-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(120, 160, image::Rgb([240, 240, 240])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    (root, paths, db, book.id, page.id)
}

#[test]
fn test_phase3_region_crud_merge_and_lock_guards() {
    let (root, _paths, db, book_id, page_id) = tmp_p3("crud");
    let r1 = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: -0.2, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("テスト1".into()), translated_text: Some("第一句".into()),
    }).unwrap();
    assert!((r1.bbox_x - 0.0).abs() < 1e-6);
    assert!(r1.manual_edited);

    let r2 = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: 0.25, bbox_y: 0.2, bbox_w: 0.35, bbox_h: 0.3,
        in_bubble: false, is_sfx: false, writing_mode: "horizontal".into(),
        source_text: Some("テスト2".into()), translated_text: Some("第二句".into()),
    }).unwrap();

    // 为第二框挂接问题点，验证合并后外键自动迁移至保留首框 r1
    let issue = create_issue_marker(&db, CreateIssueMarkerInput {
        book_id: book_id.clone(), page_id: page_id.clone(), region_id: Some(r2.id.clone()),
        pos_x: Some(0.4), pos_y: Some(0.3), kind: "typeset".into(), note: "需合并".into(),
    }).unwrap();

    let merged = merge_regions(&db, MergeRegionsInput {
        page_id: page_id.clone(), region_ids: vec![r2.id.clone(), r1.id.clone()],
    }).unwrap();
    assert_eq!(merged.len(), 1);
    let m = &merged[0];
    assert_eq!(m.id, r1.id);
    assert!((m.bbox_x - 0.0).abs() < 1e-6 && (m.bbox_w - 0.6).abs() < 1e-6);
    assert!((m.bbox_y - 0.1).abs() < 1e-6 && (m.bbox_h - 0.4).abs() < 1e-6);
    assert_eq!(m.translated_text, "第一句\n第二句");
    assert!(m.in_bubble);
    let issues = list_issue_markers(&db, &book_id, Some(&page_id), None).unwrap();
    assert_eq!(issues[0].id, issue.id);
    assert_eq!(issues[0].region_id.as_deref(), Some(r1.id.as_str()));

    // 加译锁后禁止删除
    let locked = update_region(&db, UpdateRegionInput {
        id: m.id.clone(), bbox_x: m.bbox_x, bbox_y: m.bbox_y, bbox_w: m.bbox_w, bbox_h: m.bbox_h,
        in_bubble: m.in_bubble, is_sfx: m.is_sfx, source_text: m.source_text.clone(),
        translated_text: m.translated_text.clone(), font_family: Some("SimHei".into()), font_size: Some(24.0),
        writing_mode: "vertical".into(), text_color: "#111111".into(), stroke_color: Some("#ffffff".into()),
        bg_color: None, stroke_width: 2.0, rotation: 0.0, line_height: 1.3, letter_spacing: 0.05,
        text_align: "center".into(), inpaint_mode: "lama".into(), translation_locked: true,
        inpaint_locked: false, region_locked: false, manual_edited: true,
    }).unwrap();
    assert!(locked.translation_locked);
    assert!(delete_regions(&db, page_id.clone(), vec![m.id.clone()]).is_err());

    // 整页锁定后禁止新增且不更新 updated_at，解锁后恢复
    let page_before = list_pages(&db, &book_id).unwrap().pop().unwrap();
    let p_locked = set_page_locked(&db, page_id.clone(), true).unwrap();
    assert!(p_locked.page_locked);
    assert_eq!(p_locked.updated_at, page_before.updated_at);
    assert!(create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: None, translated_text: None,
    }).is_err());
    let p_unlocked = set_page_locked(&db, page_id.clone(), false).unwrap();
    assert!(!p_unlocked.page_locked);
    assert_eq!(p_unlocked.updated_at, page_before.updated_at);
    // 已锁定气泡也禁止合并
    let r_extra = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: 0.7, bbox_y: 0.7, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: None, translated_text: None,
    }).unwrap();
    assert!(merge_regions(&db, MergeRegionsInput { page_id: page_id.clone(), region_ids: vec![m.id.clone(), r_extra.id] }).is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase3_snapshot_undo_preserves_issue_fk_and_issue_crud() {
    let (root, _paths, db, book_id, page_id) = tmp_p3("undo");
    let r1 = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("A".into()), translated_text: Some("初始译文".into()),
    }).unwrap();
    let r2 = create_region(&db, CreateRegionInput {
        page_id: page_id.clone(), bbox_x: 0.5, bbox_y: 0.5, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
        source_text: Some("B".into()), translated_text: Some("多余框".into()),
    }).unwrap();
    let m = create_issue_marker(&db, CreateIssueMarkerInput {
        book_id: book_id.clone(), page_id: page_id.clone(), region_id: Some(r1.id.clone()),
        pos_x: Some(1.5), pos_y: Some(-0.2), kind: "translation".into(), note: " 检查断行 ".into(),
    }).unwrap();
    assert_eq!(m.pos_x, Some(1.0));
    assert_eq!(m.pos_y, Some(0.0));
    assert_eq!(m.note, "检查断行");

    // 通过快照回滚删掉 r2 并恢复 r1 的译文，验证关联 issue_markers.region_id 不被置空
    assert_ne!(r2.id, r1.id);
    let cur_page = list_pages(&db, &book_id).unwrap().pop().unwrap();
    let mut snap = vec![r1.clone()];
    snap[0].translated_text = "撤销后译文".into();
    let after = sync_page_regions_snapshot(&db, page_id.clone(), cur_page.updated_at, snap).unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].translated_text, "撤销后译文");
    let listed = list_issue_markers(&db, &book_id, None, Some("open")).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].region_id.as_deref(), Some(r1.id.as_str()));

    let resolved = update_issue_marker(&db, UpdateIssueMarkerInput {
        id: m.id.clone(), kind: "typeset".into(), note: "已处理".into(), state: "resolved".into(),
    }).unwrap();
    assert!(resolved.resolved_at.is_some());
    let reopened = update_issue_marker(&db, UpdateIssueMarkerInput {
        id: m.id.clone(), kind: "typeset".into(), note: "重开".into(), state: "open".into(),
    }).unwrap();
    assert!(reopened.resolved_at.is_none());
    delete_issue_marker(&db, m.id).unwrap();
    assert!(list_issue_markers(&db, &book_id, None, None).unwrap().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase3_custom_font_route_security() {
    let root = std::env::temp_dir().join(format!("nmv2-p3-font-{}", Uuid::new_v4()));
    let fonts_dir = root.join("fonts");
    fs::create_dir_all(&fonts_dir).unwrap();
    fs::write(fonts_dir.join("漫黑体.ttf"), b"TTF_FAKE_HEADER").unwrap();
    fs::write(fonts_dir.join("notes.txt"), b"not a font").unwrap();
    fs::write(root.join("secret.ttf"), b"OUTSIDE").unwrap();

    let (mime, bytes) = read_custom_font_bytes(&fonts_dir, "漫黑体.ttf").unwrap();
    assert_eq!(mime, "font/ttf");
    assert_eq!(bytes, b"TTF_FAKE_HEADER");
    assert!(read_custom_font_bytes(&fonts_dir, "../secret.ttf").is_err());
    assert!(read_custom_font_bytes(&fonts_dir, "notes.txt").is_err());
    assert!(read_custom_font_bytes(&fonts_dir, "").is_err());
    let _ = fs::remove_dir_all(root);
}
