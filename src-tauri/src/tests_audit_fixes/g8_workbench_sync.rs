//! G8 审核修复回归：撤销与后端的两条约定。
//! NM-064：撤销基线过期的两类错误都带固定标记 `history_stale: `，前端按标记判断，不再匹配中文文案；
//! NM-016：单框重译、应用排版这类后端整体变更之后，变更前的气泡快照仍可作为撤销目标写回

use std::fs;
use std::sync::Arc;

use crate::db::models_pipeline::RegionItem;
use crate::db::models_workbench::{CreateRegionInput, UpdateRegionInput};
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_workbench::{create_region, sync_page_regions_snapshot, update_region};
use crate::db::repo_workbench_sync::{sync_checked, SnapshotGuard, STALE_HISTORY_PREFIX};
use crate::db::DbManager;
use crate::error::AppError;
use crate::media::importer::import_folder;
use crate::tests::TempDirGuard;
use crate::tests_final_audit::tmp_fa;

/// 一页里建两个气泡（译文「甲」「乙」），返回书 id、页面 id、页面版本与气泡列表
fn page_with_two_regions(tag: &str) -> (TempDirGuard, Arc<DbManager>, String, String, String, Vec<RegionItem>) {
    let (root, _paths, db) = tmp_fa(tag);
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("01.png"), crate::tests_final_audit::png_bytes(16, 16, [200, 200, 200])).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let page_id = pages[0].id.clone();
    for text in ["甲", "乙"] {
        create_region(&db, CreateRegionInput {
            page_id: page_id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
            in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
            source_text: Some("A".into()), translated_text: Some(text.into()),
        }).unwrap();
    }
    let regions = list_page_regions(&db, &page_id).unwrap();
    (root, db, book.id, page_id, pages[0].updated_at.clone(), regions)
}

fn validation_text(result: Result<Vec<RegionItem>, AppError>) -> String {
    let err = result.err().expect("撤销基线过期必须被拒绝");
    assert!(matches!(err, AppError::Validation(_)), "撤销基线过期应是 Validation 错误: {err:?}");
    err.to_string()
}

fn texts(regions: &[RegionItem]) -> Vec<&str> {
    regions.iter().map(|r| r.translated_text.as_str()).collect()
}

#[test]
fn g8_stale_page_version_error_carries_history_marker() {
    let (_root, db, _book_id, page_id, _page_updated_at, regions) = page_with_two_regions("g8-stale-page");
    // 页面版本号对不上（这一页被流水线更新过）
    let err = validation_text(sync_page_regions_snapshot(&db, page_id, "stale-ts".into(), regions));
    assert!(err.contains(STALE_HISTORY_PREFIX), "错误必须带固定标记，前端据此判断是否放弃撤销: {err}");
}

#[test]
fn g8_changed_regions_error_carries_history_marker() {
    let (_root, db, _book_id, page_id, page_updated_at, regions) = page_with_two_regions("g8-stale-regions");
    // 气泡或打点在别处被改过：基线里的气泡版本与库中不一致
    let mut expected = regions.clone();
    expected[0].updated_at = "2000-01-01T00:00:00Z".into();
    let guard = SnapshotGuard { expected_regions: expected, expected_links: vec![], links: vec![] };
    let err = validation_text(sync_checked(&db, page_id, page_updated_at, regions, Some(guard)));
    assert!(err.contains(STALE_HISTORY_PREFIX), "错误必须带固定标记，前端据此判断是否放弃撤销: {err}");
}

#[test]
fn g8_undo_writes_older_snapshot_back_on_latest_page_version() {
    let (_root, db, book_id, page_id, _page_updated_at, before) = page_with_two_regions("g8-undo-external");
    assert_eq!(texts(&before), ["甲", "乙"]);

    // 模拟单框重译：后端整体改写了这一页的气泡内容
    let target = before[1].clone();
    update_region(&db, UpdateRegionInput {
        id: target.id.clone(), bbox_x: target.bbox_x, bbox_y: target.bbox_y, bbox_w: target.bbox_w, bbox_h: target.bbox_h,
        in_bubble: true, is_sfx: false, source_text: "A".into(), translated_text: "重译后的译文".into(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25, letter_spacing: 0.0,
        text_align: "center".into(), inpaint_mode: "lama".into(), translation_locked: false, inpaint_locked: false,
        region_locked: false, manual_edited: false,
    }).unwrap();
    let current = list_page_regions(&db, &page_id).unwrap();
    assert_eq!(texts(&current), ["甲", "重译后的译文"]);
    let latest_page_updated_at = list_pages(&db, &book_id).unwrap()[0].updated_at.clone();

    // 撤销这一步：以最新版本为基线，把重译前的快照写回
    let guard = SnapshotGuard { expected_regions: current, expected_links: vec![], links: vec![] };
    let restored = sync_checked(&db, page_id.clone(), latest_page_updated_at, before, Some(guard)).unwrap();
    assert_eq!(texts(&restored), ["甲", "乙"], "撤销后应恢复重译前的译文");
    assert_eq!(texts(&list_page_regions(&db, &page_id).unwrap()), ["甲", "乙"], "重译前的译文应真正写回数据库");
}
