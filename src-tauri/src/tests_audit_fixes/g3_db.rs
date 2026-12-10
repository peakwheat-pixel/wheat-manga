//! G3 审核修复回归：删章节前核对缓存引用（NM-003）、OCR 写回落库字号（NM-007）、写者线程接住 panic（NM-009）、
//! 快速工作区并发只建一次（NM-038）、损坏的设置项记日志（NM-039）

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::RgbImage;
use serde_json::json;

use crate::db::models_workbench::UpdateRegionInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{delete_book, list_pages, NewPageInput};
use crate::db::repo_books_meta::{create_book, get_or_create_quick_workspace};
use crate::db::repo_chapters::{delete_chapter, insert_scanned_chapter, list_book_chapters, NewChapterInput};
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, update_region_ocr_color, DetectedRegionInsert};
use crate::db::repo_settings::{get_all_settings, set_setting};
use crate::db::repo_workbench::update_region;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::importer::{import_folder, import_images};

use super::LogDirGuard;

fn png_bytes() -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    RgbImage::from_pixel(8, 8, image::Rgb([4, 5, 6])).write_to(&mut buf, image::ImageFormat::Png).unwrap();
    buf.into_inner()
}

fn open_db(root: &Path) -> DbManager {
    DbManager::open(AppPaths::from_root(root.to_path_buf(), false).unwrap()).unwrap()
}

/// 建「合集」书 + 一章一页，并给该页写一张底图（库处于「来源都不在缓存目录」的干净状态）
fn setup_chapter_with_clean(db: &DbManager, root: &Path) -> (String, String, PathBuf) {
    let col = create_book(db, "合集".into(), "ja".into(), "skip".into(), None, None).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(16, 16, image::Rgb([1, 2, 3])).save(src.join("01.png")).unwrap();
    let page_id = uuid::Uuid::new_v4().to_string();
    let chapter = insert_scanned_chapter(db, NewChapterInput {
        id: uuid::Uuid::new_v4().to_string(),
        book_id: col.id.clone(),
        title: "第1话".into(),
        source_type: "folder".into(),
        source_path: src.to_string_lossy().into_owned(),
        pages: vec![NewPageInput { id: page_id.clone(), page_index: 0, rel_path: "01.png".into(), width: 16, height: 16, is_webtoon_strip: false }],
    }).unwrap();
    let clean = db.checked_clean_target(&col.id, &page_id).unwrap();
    fs::write(&clean, b"precious clean").unwrap();
    db.write({
        let (pid, rel) = (page_id.clone(), format!("cache/clean/{}/{}.png", col.id, page_id));
        move |conn| { conn.execute("UPDATE pages SET clean_image_path = ?1 WHERE id = ?2", rusqlite::params![rel, pid])?; Ok(()) }
    }).unwrap();
    (col.id, chapter.id, clean)
}

#[test]
fn delete_chapter_rejects_referenced_clean_cache() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g3-delete-chapter");
    let db = open_db(&root);
    let (book_id, chapter_id, clean) = setup_chapter_with_clean(&db, &root);

    // 模拟外部改动：另一本书（images）的一页直接指向了缓存里的这张底图，全库来源因此落在缓存目录内
    let other = root.join("other.png");
    fs::write(&other, png_bytes()).unwrap();
    let thief = import_images(&db, &[other], "ja".into(), "skip".into()).unwrap();
    let (rel, bid) = (clean.to_string_lossy().to_string(), thief.id.clone());
    db.write(move |conn| { conn.execute("UPDATE pages SET rel_path = ?1 WHERE book_id = ?2", rusqlite::params![rel, bid])?; Ok(()) }).unwrap();

    let err = delete_chapter(&db, chapter_id.clone()).err().expect("底图被当作原件引用时不得删除章节");
    assert!(err.to_string().contains("仍被书架作为原件引用"), "{err}");
    assert_eq!(fs::read(&clean).unwrap(), b"precious clean", "被引用的底图文件必须仍在");
    assert!(list_book_chapters(&db, &book_id).unwrap().iter().any(|c| c.id == chapter_id), "命中引用时应整体中止，章节不得被删");

    // 引用解除后章节可以正常删除，底图随之清理
    delete_book(&db, thief.id).unwrap();
    delete_chapter(&db, chapter_id.clone()).unwrap();
    assert!(!clean.exists(), "引用解除后删除章节应清理底图");
    assert!(list_book_chapters(&db, &book_id).unwrap().iter().all(|c| c.id != chapter_id));
}

#[test]
fn ocr_write_persists_font_size() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g3-ocr-font-size");
    let db = open_db(&root);
    let src = root.join("m");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(40, 40, image::Rgb([30, 60, 90])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.2, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: None, bbox_x: 0.5, bbox_y: 0.5, bbox_w: 0.3, bbox_h: 0.2, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();

    // 未手动编辑的框：颜色分析得到的字号落库
    update_region_ocr_color(&db, regs[0].id.clone(), "こんにちは".into(), "#111111".into(), None, None, 18.0, "vertical".into()).unwrap();
    let r0 = list_page_regions(&db, &page.id).unwrap().remove(0);
    assert_eq!(r0.font_size, Some(18.0));
    assert_eq!(r0.source_text, "こんにちは");

    // 手动编辑过的框（字号 33.0）：OCR 写回不改字号
    let edited = update_region(&db, UpdateRegionInput {
        id: regs[1].id.clone(), bbox_x: 0.5, bbox_y: 0.5, bbox_w: 0.3, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, source_text: "".into(), translated_text: "".into(),
        font_family: None, font_size: Some(33.0), writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: true,
    }).unwrap();
    assert_eq!(edited.font_size, Some(33.0));
    update_region_ocr_color(&db, regs[1].id.clone(), "こんにちは".into(), "#111111".into(), None, None, 18.0, "vertical".into()).unwrap();
    let r1 = list_page_regions(&db, &page.id).unwrap().remove(1);
    assert_eq!(r1.font_size, Some(33.0), "manual_edited = 1 的框字号保持原值");
    assert_eq!(r1.text_color, "#000000", "manual_edited = 1 的框颜色同样不被 OCR 写回覆盖");
}

#[test]
fn writer_thread_survives_panicking_task() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g3-writer-panic");
    let db = open_db(&root);
    set_setting(&db, "probe.before".into(), json!(1)).unwrap();

    let first: AppResult<()> = db.write(|_conn| -> AppResult<()> { panic!("boom inside write task") });
    let err = first.err().expect("panic 的写任务应返回 Err");
    assert!(matches!(err, AppError::Channel(ref m) if m.contains("panic")), "实际: {err:?}");

    // 随后的写入照常成功，之前的数据仍在
    set_setting(&db, "probe.after".into(), json!(2)).unwrap();
    let all = get_all_settings(&db).unwrap();
    assert_eq!(all.get("probe.before"), Some(&json!(1)));
    assert_eq!(all.get("probe.after"), Some(&json!(2)));

    // 事务中途 panic：事务回滚，连接仍可继续使用
    let in_tx: AppResult<()> = db.write(|conn| -> AppResult<()> {
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO app_settings (key, value_json, updated_at) VALUES ('probe.tx', '1', 'x')", [])?;
        panic!("panic inside transaction");
    });
    assert!(in_tx.is_err());
    assert!(get_all_settings(&db).unwrap().get("probe.tx").is_none(), "panic 的事务不应留下半完成状态");
    set_setting(&db, "probe.final".into(), json!(3)).unwrap();
}

#[test]
fn quick_workspace_created_once_under_concurrency() {
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g3-quick-ws");
    let db = open_db(&root);
    let barrier = std::sync::Barrier::new(4);
    let (db, barrier) = (&db, &barrier);
    let ids: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..4)
            .map(|_| s.spawn(move || {
                barrier.wait();
                get_or_create_quick_workspace(db).unwrap().id
            }))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(ids.windows(2).all(|w| w[0] == w[1]), "并发调用应拿到同一个快速工作区: {ids:?}");

    let count = db.read(|c| -> AppResult<i64> {
        Ok(c.query_row("SELECT COUNT(*) FROM books WHERE is_quick_workspace = 1", [], |r| r.get(0))?)
    }).unwrap();
    assert_eq!(count, 1, "is_quick_workspace = 1 的行只能有 1 行");
}

#[test]
fn corrupt_setting_is_logged() {
    let _lock = crate::tests::LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = crate::tests::TempDirGuard::new("nmv2-fix-g3-corrupt-setting");
    let db = open_db(&root);
    let logs = LogDirGuard::new("fix-g3-corrupt");
    db.write(|c| { c.execute("INSERT INTO app_settings (key, value_json, updated_at) VALUES ('probe.corrupt', '{not json', 'x')", [])?; Ok(()) }).unwrap();

    let all = get_all_settings(&db).unwrap();
    assert!(!all.contains_key("probe.corrupt"), "损坏的设置项仍回落默认值（不出现在结果里）");

    let jsonl = fs::read_to_string(logs.dir.join("errors.jsonl")).expect("应生成 errors.jsonl");
    let hit = jsonl.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|row| row["stage"] == "corrupt_json");
    let row = hit.unwrap_or_else(|| panic!("errors.jsonl 中应有 corrupt_json 记录: {jsonl}"));
    assert_eq!(row["context"]["key"], "probe.corrupt", "日志里要出现设置键名");
    let ctx = row["context"].as_object().expect("context 应为对象");
    assert!(ctx.keys().all(|k| k == "key" || k == "error"), "不得记录设置值: {ctx:?}");
}
