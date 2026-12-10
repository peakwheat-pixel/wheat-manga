//! G16 审核修复回归（NM-091）：第 4.1 节「写入路径 × 锁矩阵」里只加译文锁一侧的用例。
//! 此前的锁测试只覆盖擦除锁与手动标记；译文锁在重新检测、OCR 写回、译文写回、单框重译这些路径上的保护没有测试。
//! 矩阵其余各行对应的既有测试见修复日志 NM-091 一行；端到端的流水线路径在 `g16_lock_pipeline.rs`。

use std::sync::Arc;

use rusqlite::params;

use super::pipeline_support::{mock_reg, only_page, setup_book, FixedOcr};
use crate::ai::engine_hub::EngineHub;
use crate::db::models_pipeline::{RegionItem, SaveGlossaryInput};
use crate::db::repo_books::{delete_book, list_pages};
use crate::db::repo_chapters::{delete_chapter, list_book_chapters};
use crate::db::repo_glossary::{confirm_book_auto_glossary, upsert_glossary_term};
use crate::db::repo_page_status::{commit_page_translation, BranchState};
use crate::db::repo_regions::{
    batch_update_region_ocr_color, list_page_regions, replace_unlocked_regions, update_region_ocr_color,
    update_region_translation, DetectedRegionInsert,
};
use crate::db::repo_workbench_sync::{set_page_locked, sync_page_regions_snapshot};
use crate::db::DbManager;
use crate::error::AppError;
use crate::pipeline::region_ocr::ocr_single_region_with;
use crate::pipeline::region_ops::retranslate_single_region;

/// 一页三个框，原文分别是 `LOCKED-SRC` / `FREE-SRC` / `ERASED-SRC`，译文统一是「旧译文」；
/// 第 1 个只加译文锁，第 2 个不加锁，第 3 个只加擦除锁
fn three_boxes(tag: &str) -> (crate::tests::TempDirGuard, Arc<DbManager>, String, String, Vec<RegionItem>) {
    let (root, db, bid, pid) = setup_book(tag, &["LOCKED-SRC", "FREE-SRC", "ERASED-SRC"]);
    let first = list_page_regions(&db, &pid).unwrap();
    let (locked, erased, page) = (first[0].id.clone(), first[2].id.clone(), pid.clone());
    db.write(move |c| {
        c.execute("UPDATE regions SET translated_text = '旧译文' WHERE page_id = ?1", params![page])?;
        c.execute("UPDATE regions SET translation_locked = 1 WHERE id = ?1", params![locked])?;
        c.execute("UPDATE regions SET inpaint_locked = 1 WHERE id = ?1", params![erased])?;
        Ok(())
    }).unwrap();
    let rows = list_page_regions(&db, &pid).unwrap();
    (root, db, bid, pid, rows)
}

fn row<'a>(rows: &'a [RegionItem], id: &str) -> &'a RegionItem {
    rows.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("气泡 {id} 应仍存在"))
}

fn texts(rows: &[RegionItem]) -> Vec<&str> {
    rows.iter().map(|r| r.translated_text.as_str()).collect()
}

fn detected_at(y: f64) -> DetectedRegionInsert {
    DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: y, bbox_w: 0.3, bbox_h: 0.08,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
    }
}

/// 矩阵第 1 行：整卷流水线重新检测时，只加译文锁的框连同译文原样保留，新结果不会在它上面再叠一个框
#[test]
fn g16_redetect_keeps_translation_locked_box() {
    let (_root, db, _bid, pid, before) = three_boxes("g16-redetect");
    // 新检测结果：一个与译锁框位置重合，一个位置全新
    let after = replace_unlocked_regions(&db, pid.clone(), vec![detected_at(before[0].bbox_y), detected_at(0.7)]).unwrap();
    let locked = row(&after, &before[0].id);
    assert_eq!((locked.translated_text.as_str(), locked.source_text.as_str(), locked.translation_locked), ("旧译文", "LOCKED-SRC", true), "译锁框的原文、译文与锁标志不得改动");
    assert_eq!(locked.updated_at, before[0].updated_at, "译锁框整行都不该被碰");
    assert!(row(&after, &before[2].id).inpaint_locked, "擦锁框同样保留");
    assert!(!after.iter().any(|r| r.id == before[1].id), "没有加锁的框被新检测结果替换");
    assert_eq!(after.len(), 3, "译锁框 + 擦锁框 + 1 个新框");
    assert!(!after.iter().any(|r| r.id != locked.id && r.bbox_y == locked.bbox_y), "译锁框的位置不得再叠一个重复框");
}

/// 矩阵第 2 行：OCR 写回原文与颜色样式时跳过译锁框，没有加锁的框照常写回
#[test]
fn g16_ocr_writeback_skips_translation_locked_box() {
    let (_root, db, _bid, pid, before) = three_boxes("g16-ocr-write");
    update_region_ocr_color(&db, before[0].id.clone(), "新原文".into(), "#123456".into(), Some("#abcdef".into()), None, 20.0, "vertical".into()).unwrap();
    let batch = |id: &str| (id.to_string(), "新原文".to_string(), "#123456".to_string(), Some("#abcdef".to_string()), None, 20.0, "vertical".to_string());
    batch_update_region_ocr_color(&db, vec![batch(&before[1].id), batch(&before[2].id)]).unwrap();
    let after = list_page_regions(&db, &pid).unwrap();
    let locked = row(&after, &before[0].id);
    assert_eq!((locked.source_text.as_str(), locked.text_color.as_str(), locked.font_size, locked.updated_at.as_str()), (before[0].source_text.as_str(), before[0].text_color.as_str(), before[0].font_size, before[0].updated_at.as_str()), "译锁框的原文与样式不得被 OCR 写回改动");
    let free = row(&after, &before[1].id);
    assert_eq!((free.source_text.as_str(), free.text_color.as_str(), free.font_size), ("新原文", "#123456", Some(20.0)), "没有加锁的框照常写回");
}

/// 矩阵第 3 行：译文写回只写未加译文锁的框；单框强制重译用的写入函数在 SQL 层同样跳过译锁框
#[test]
fn g16_translation_commit_skips_translation_locked_box() {
    let (_root, db, _bid, pid, before) = three_boxes("g16-translate-commit");
    commit_page_translation(&db, pid.clone(), vec![
        (before[0].id.clone(), "流水线译文".into()),
        (before[1].id.clone(), "流水线译文".into()),
    ], BranchState::Done, None).unwrap();
    update_region_translation(&db, before[0].id.clone(), "强制重译".into(), true).unwrap();
    let after = list_page_regions(&db, &pid).unwrap();
    assert_eq!(row(&after, &before[0].id).translated_text, "旧译文", "译锁框的译文不得被批量写回或强制重译改动");
    assert_eq!(row(&after, &before[1].id).translated_text, "流水线译文", "没有加锁的框照常写入");
}

/// 矩阵第 6 行：单框重译在入口就拒绝译锁框与整页锁定的页，不会改动译文
#[test]
fn g16_retranslate_rejects_translation_locked_and_page_locked() {
    let (_root, db, _bid, pid, before) = three_boxes("g16-retranslate");
    let (hub, registry) = (Arc::new(EngineHub::new()), mock_reg());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let err = rt.block_on(retranslate_single_region(&db, &hub, &registry, &before[0].id, None, None))
        .err().expect("译锁框不得重译");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    set_page_locked(&db, pid.clone(), true).unwrap();
    let err = rt.block_on(retranslate_single_region(&db, &hub, &registry, &before[1].id, None, None))
        .err().expect("整页锁定时不得重译");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert_eq!(texts(&list_page_regions(&db, &pid).unwrap()), ["旧译文", "旧译文", "旧译文"]);
}

/// 矩阵第 7 行：单框 OCR 只改原文；译锁框的译文与锁标志不动
#[test]
fn g16_single_region_ocr_keeps_translation_of_locked_box() {
    let (_root, db, _bid, _pid, before) = three_boxes("g16-single-ocr");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let updated = rt.block_on(ocr_single_region_with(&db, &before[0].id, |_| Ok(Arc::new(FixedOcr("识别出的原文"))))).unwrap();
    assert_eq!(updated.source_text, "识别出的原文");
    assert_eq!((updated.translated_text.as_str(), updated.translation_locked), ("旧译文", true), "单框 OCR 不得改动译锁框的译文，也不得解除译文锁");
}

/// 矩阵第 14 行：术语表的增改与确认不触碰任何气泡（术语只在翻译请求里起约束作用，没有回填译文的入口）
#[test]
fn g16_glossary_writes_never_touch_regions() {
    let (_root, db, bid, pid, _before) = three_boxes("g16-glossary");
    let snapshot = format!("{:?}", list_page_regions(&db, &pid).unwrap());
    let term = upsert_glossary_term(&db, SaveGlossaryInput {
        id: None, book_id: Some(bid.clone()), source_term: "山田".into(), target_term: "Yamada".into(),
        is_do_not_translate: false, note: Some("auto".into()),
    }).unwrap();
    upsert_glossary_term(&db, SaveGlossaryInput {
        id: Some(term.id.clone()), book_id: Some(bid.clone()), source_term: "山田".into(), target_term: "哈达".into(),
        is_do_not_translate: true, note: Some("auto".into()),
    }).unwrap();
    confirm_book_auto_glossary(&db, bid.clone()).unwrap();
    assert_eq!(format!("{:?}", list_page_regions(&db, &pid).unwrap()), snapshot, "术语表的写入不得改动任何气泡");
}

/// 矩阵第 13、15 行：工作台编辑、撤销与文本导入走的快照同步不能删掉带锁的气泡（译文锁或擦除锁），
/// 整次同步被拒绝、气泡原样保留；去掉没加锁的框则照常通过
#[test]
fn g16_snapshot_sync_refuses_to_delete_locked_box() {
    let (_root, db, bid, pid, before) = three_boxes("g16-sync-locked");
    let current = only_page(&db, &bid);
    let rows = list_page_regions(&db, &pid).unwrap();
    let without = |id: &str| rows.iter().filter(|r| r.id != id).cloned().collect::<Vec<_>>();
    for locked in [&before[0].id, &before[2].id] {
        let err = sync_page_regions_snapshot(&db, pid.clone(), current.updated_at.clone(), without(locked))
            .err().expect("快照里缺少带锁的气泡时必须拒绝");
        assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    }
    assert_eq!(texts(&list_page_regions(&db, &pid).unwrap()), ["旧译文", "旧译文", "旧译文"], "被拒绝的同步不得改动任何气泡");
    sync_page_regions_snapshot(&db, pid.clone(), current.updated_at.clone(), without(&before[1].id)).expect("去掉没加锁的框应照常同步");
    assert_eq!(list_page_regions(&db, &pid).unwrap().len(), 2);
}

/// 矩阵第 16、17 行：删除章节 / 书籍是用户的显式操作，不受任何锁约束，带锁的气泡随页面一并删除
#[test]
fn g16_deleting_chapter_or_book_is_not_blocked_by_locks() {
    let (_root, db, bid, pid, before) = three_boxes("g16-delete-chapter");
    db.write({
        let (touched, erased, boxed) = (before[0].id.clone(), before[1].id.clone(), before[2].id.clone());
        move |conn| {
            conn.execute("UPDATE regions SET region_locked = 1 WHERE id = ?1", params![boxed])?;
            conn.execute("UPDATE regions SET manual_edited = 1 WHERE id IN (?1, ?2)", params![touched, erased])?;
            Ok(())
        }
    }).unwrap();
    let chapter = list_book_chapters(&db, &bid).unwrap().into_iter().next().expect("导入的书有章节");
    delete_chapter(&db, chapter.id).unwrap();
    assert!(list_pages(&db, &bid).unwrap().is_empty(), "章节下的页面一并删除");
    assert!(list_page_regions(&db, &pid).unwrap().is_empty(), "带锁的气泡随页面删除，锁不阻止用户显式删除");

    let (_root, db, bid, pid, _before) = three_boxes("g16-delete-book");
    delete_book(&db, bid.clone()).unwrap();
    assert!(list_pages(&db, &bid).unwrap().is_empty(), "整书删除后页面不复存在");
    assert!(list_page_regions(&db, &pid).unwrap().is_empty(), "带锁的气泡随整书删除");
}
