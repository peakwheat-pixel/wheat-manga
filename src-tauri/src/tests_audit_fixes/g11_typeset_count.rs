//! D11（NM-066）：整卷确认框显示的「将改写的气泡数」由后端只读统计。这里断言统计不写库，
//! 且统计口径与随后实际重排版的改写范围逐项一致。

use std::fs;
use std::sync::Arc;

use image::{Rgb, RgbImage};
use rusqlite::params;

use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench_sync::set_page_locked;
use crate::db::DbManager;
use crate::media::importer::import_folder;
use crate::pipeline::retypeset::{apply_typeset_to_scope, count_typeset_to_scope};
use crate::tests_final_audit::tmp_fa;

/// 三页的书，每页的气泡数依次为 3、2、4，返回书 id 与按页序排列的各页 id
fn setup_three_pages(tag: &str) -> (crate::tests::TempDirGuard, Arc<DbManager>, String, Vec<String>) {
    let (root, _paths, db) = tmp_fa(tag);
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=3 {
        RgbImage::from_pixel(60, 80, Rgb([180, 180, 180])).save(dir.join(format!("0{i}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let mut pages = list_pages(&db, &book.id).unwrap();
    pages.sort_by_key(|p| p.page_index);
    for (n, page) in [3usize, 2, 4].into_iter().zip(&pages) {
        let inserts: Vec<DetectedRegionInsert> = (0..n)
            .map(|i| DetectedRegionInsert {
                sort_order: i as i64, panel_index: None, bbox_x: 0.1, bbox_y: 0.05 + 0.1 * i as f64, bbox_w: 0.3, bbox_h: 0.08,
                polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
            })
            .collect();
        replace_unlocked_regions(&db, page.id.clone(), inserts).unwrap();
    }
    (root, db, book.id, pages.iter().map(|p| p.id.clone()).collect())
}

fn region_ids(db: &DbManager, pid: &str) -> Vec<String> {
    list_page_regions(db, pid).unwrap().into_iter().map(|r| r.id).collect()
}

/// 把某个框的标记列（测试里只用了 manual_edited、region_locked）置为 1
fn set_flag(db: &DbManager, column: &str, id: &str) {
    let sql = format!("UPDATE regions SET {column} = 1 WHERE id = ?1");
    let id = id.to_string();
    db.write(move |c| {
        c.execute(&sql, params![id])?;
        Ok(())
    })
    .unwrap();
}

fn regions_snapshot(db: &DbManager, pids: &[String]) -> Vec<String> {
    pids.iter().map(|pid| format!("{:?}", list_page_regions(db, pid).unwrap())).collect()
}

#[test]
fn typeset_target_count_is_read_only_and_matches_actual_rewrite() {
    let (_root, db, bid, pids) = setup_three_pages("g11-typeset-count");
    // 第 2 页整页锁定；第 1 页第 2 个框手动调过样式；第 3 页第 2 个框框锁定
    set_page_locked(&db, pids[1].clone(), true).unwrap();
    set_flag(&db, "manual_edited", &region_ids(&db, &pids[0])[1]);
    set_flag(&db, "region_locked", &region_ids(&db, &pids[2])[1]);
    let page_updated: Vec<String> = list_pages(&db, &bid).unwrap().into_iter().map(|p| p.updated_at).collect();

    // 不覆盖手动精修：第 1 页 2 个 + 第 3 页 3 个；锁定页、手动调过的框、框锁定的框都不计
    let before = regions_snapshot(&db, &pids);
    assert_eq!(count_typeset_to_scope(&db, &bid, None, false).unwrap(), (2, 5));
    assert_eq!(regions_snapshot(&db, &pids), before, "统计不得改写气泡");
    assert_eq!(
        list_pages(&db, &bid).unwrap().into_iter().map(|p| p.updated_at).collect::<Vec<_>>(),
        page_updated,
        "统计不得改写页面记录"
    );
    assert_eq!(apply_typeset_to_scope(&db, &bid, None, false).unwrap(), (2, 5), "统计到的数量就是实际改写的数量");

    // 覆盖手动精修：手动调过的框也计入，框锁定的仍不计
    assert_eq!(count_typeset_to_scope(&db, &bid, None, true).unwrap(), (2, 6));
    assert_eq!(apply_typeset_to_scope(&db, &bid, None, true).unwrap(), (2, 6));

    // 单页范围同样一致；锁定页、不存在的页都是 0
    assert_eq!(count_typeset_to_scope(&db, &bid, Some(&pids[2]), false).unwrap(), (1, 3));
    assert_eq!(apply_typeset_to_scope(&db, &bid, Some(&pids[2]), false).unwrap(), (1, 3));
    assert_eq!(count_typeset_to_scope(&db, &bid, Some(&pids[1]), false).unwrap(), (0, 0), "整页锁定的页不在范围内");
    assert_eq!(count_typeset_to_scope(&db, &bid, Some("no-such-page"), false).unwrap(), (0, 0));
}
