//! 分话导出（单 ZIP 按话分文件夹 / 每话独立 ZIP / 独立图片分文件夹 / 平铺）与原文件重定位、批量迁移回归测试

use std::fs::{self, File};
use std::io::Read;
use std::time::Instant;

use zip::ZipArchive;

use crate::db::models_workbench::CreateRegionInput;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_relocate::{
    apply_migrate_source_prefix, apply_relocate_source, inspect_book_sources,
    preview_migrate_source_prefix, preview_relocate_source,
};
use crate::db::repo_workbench::create_region;
use crate::export::types::ExportTarget;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;
use crate::media::reader::read_page_raw;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn make_two_chapter_book(root: &std::path::Path, db: &crate::db::DbManager, dir_name: &str) -> (String, std::path::PathBuf) {
    let book_dir = root.join(dir_name);
    let ch1 = book_dir.join("第1话");
    let ch2 = book_dir.join("第2话");
    fs::create_dir_all(&ch1).unwrap();
    fs::create_dir_all(&ch2).unwrap();
    fs::write(ch1.join("01.png"), png_bytes(16, 16, [10, 20, 30])).unwrap();
    fs::write(ch1.join("02.png"), png_bytes(16, 16, [11, 21, 31])).unwrap();
    fs::write(ch2.join("01.png"), png_bytes(16, 16, [40, 50, 60])).unwrap();
    let book = import_folder(db, &book_dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(book.chapter_count, 2);
    assert_eq!(book.page_count, 3);
    (book.id, book_dir)
}

#[test]
fn export_supports_chapter_folders_flat_and_separate_chapter_zips() {
    let (root, _paths, db) = tmp_fa("export-chapter-modes");
    let (book_id, _dir) = make_two_chapter_book(&root, &db, "多话测试");
    let pages = list_pages(&db, &book_id).unwrap();
    let mgr = ExportManager::new();

    // 1. 默认 zip：单 ZIP 内按章节分文件夹，每话内页码从 0001 起算
    let zip_grouped = root.join("grouped.zip");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
        upscale_enabled: false, include_text: false,
    }, &zip_grouped).unwrap();
    for (i, p) in pages.iter().enumerate() {
        mgr.append_page(&db, &sid, i, p.id.clone(), 16, 16, png_bytes(16, 16, [i as u8, 2, 3]), None).unwrap();
    }
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 3);
    let mut ar = ZipArchive::new(File::open(&zip_grouped).unwrap()).unwrap();
    let names: Vec<String> = (0..ar.len()).map(|i| ar.by_index(i).unwrap().name().to_string()).collect();
    assert_eq!(names, vec!["01 - 第1话/0001.png", "01 - 第1话/0002.png", "02 - 第2话/0001.png"]);

    // 2. zip_flat：平铺单目录
    let zip_flat = root.join("flat.zip");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip_flat".into(), image_format: "png".into(),
        upscale_enabled: false, include_text: false,
    }, &zip_flat).unwrap();
    for (i, p) in pages.iter().enumerate() {
        mgr.append_page(&db, &sid, i, p.id.clone(), 16, 16, png_bytes(16, 16, [i as u8, 4, 5]), None).unwrap();
    }
    mgr.finalize_session(&db, &sid).unwrap();
    let mut ar_flat = ZipArchive::new(File::open(&zip_flat).unwrap()).unwrap();
    let flat_names: Vec<String> = (0..ar_flat.len()).map(|i| ar_flat.by_index(i).unwrap().name().to_string()).collect();
    assert_eq!(flat_names, vec!["0001.png", "0002.png", "0003.png"]);

    // 3. chapter_zips：每话独立 ZIP 存入新建输出目录
    let out_parent = root.join("multi-out");
    fs::create_dir_all(&out_parent).unwrap();
    let target = ExportTarget::capture_output_directory(out_parent.clone(), "ZIP分话", "多话测试").unwrap();
    let expected_dir = target.path().to_path_buf();
    let token = mgr.path_grants().issue_target(target, Instant::now()).unwrap();
    let app_state = crate::state::AppState {
        db: db.clone(),
        model_registry: std::sync::Arc::new(std::sync::RwLock::new(Vec::new())),
        engine_hub: std::sync::Arc::new(crate::ai::engine_hub::EngineHub::new()),
        pipeline_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        pipeline_lock: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        pipeline_lock_holder: std::sync::Arc::new(std::sync::RwLock::new(None)),
        export_manager: std::sync::Arc::new(ExportManager::new()),
    };
    let sid = mgr.begin_with_lease(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "chapter_zips".into(), image_format: "png".into(),
        upscale_enabled: false, include_text: false,
    }, &token, app_state.acquire_export().unwrap()).unwrap();
    for (i, p) in pages.iter().enumerate() {
        mgr.append_page(&db, &sid, i, p.id.clone(), 16, 16, png_bytes(16, 16, [i as u8, 8, 9]), None).unwrap();
    }
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 3);
    let ch1_zip = expected_dir.join("01 - 第1话.zip");
    let ch2_zip = expected_dir.join("02 - 第2话.zip");
    assert!(ch1_zip.is_file() && ch2_zip.is_file());
    let mut z1 = ZipArchive::new(File::open(&ch1_zip).unwrap()).unwrap();
    assert_eq!(z1.len(), 2);
    let mut buf = Vec::new();
    z1.by_name("0001.png").unwrap().read_to_end(&mut buf).unwrap();
    assert_eq!(buf, png_bytes(16, 16, [0, 8, 9]));
    let z2 = ZipArchive::new(File::open(&ch2_zip).unwrap()).unwrap();
    assert_eq!(z2.len(), 1);
}

#[test]
fn relocate_single_book_and_migrate_prefix_preserve_translations_and_guard_boundaries() {
    let (root, paths, db) = tmp_fa("relocate-and-migrate");
    let old_library = root.join("漫画");
    let sibling_library = root.join("漫画2");
    fs::create_dir_all(&old_library).unwrap();
    fs::create_dir_all(&sibling_library).unwrap();

    let (book_id, old_book_dir) = make_two_chapter_book(&old_library, &db, "测试漫");
    let (_sibling_id, _sibling_dir) = make_two_chapter_book(&sibling_library, &db, "不该被误改");
    let pages = list_pages(&db, &book_id).unwrap();
    create_region(&db, CreateRegionInput {
        page_id: pages[0].id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.4, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("テスト".into()), translated_text: Some("保留的译文".into()),
    }).unwrap();

    // 移动原文件夹后检测到缺失
    let moved_book_dir = root.join("单书新家").join("测试漫");
    fs::create_dir_all(moved_book_dir.parent().unwrap()).unwrap();
    fs::rename(&old_book_dir, &moved_book_dir).unwrap();

    let health = inspect_book_sources(&db, &book_id).unwrap();
    assert!(health.book_missing);
    assert_eq!(health.missing_chapter_ids.len(), 2);
    assert!(read_page_raw(&db, &pages[0].id).is_err());

    // 拒绝重定位到自身缓存目录 & 拒绝 0 匹配目录
    assert!(preview_relocate_source(&db, &book_id, None, &paths.clean_cache_dir.to_string_lossy()).is_err());
    let empty_dir = root.join("empty");
    fs::create_dir_all(&empty_dir).unwrap();
    let bad_preview = preview_relocate_source(&db, &book_id, None, &empty_dir.to_string_lossy()).unwrap();
    assert!(!bad_preview.can_apply);

    // 单书重定位：100% 匹配，应用后恢复原图可读且保留全部译文
    let preview = preview_relocate_source(&db, &book_id, None, &moved_book_dir.to_string_lossy()).unwrap();
    assert!(preview.can_apply);
    assert_eq!((preview.matched_pages, preview.total_pages, preview.affected_chapters), (3, 3, 2));
    let applied = apply_relocate_source(&db, &book_id, None, &moved_book_dir.to_string_lossy()).unwrap();
    assert_eq!((applied.updated_books, applied.updated_chapters), (1, 2));
    assert!(!inspect_book_sources(&db, &book_id).unwrap().book_missing);
    assert!(read_page_raw(&db, &pages[0].id).is_ok());
    assert_eq!(list_page_regions(&db, &pages[0].id).unwrap()[0].translated_text, "保留的译文");

    // 批量迁移前缀：先把目录挪到新根，校验严格路径边界（不会命中 `漫画2`）
    let final_library = root.join("新大盘");
    fs::create_dir_all(&final_library).unwrap();
    fs::rename(&moved_book_dir, final_library.join("测试漫")).unwrap();
    let old_prefix = root.join("单书新家").to_string_lossy().into_owned();
    let new_prefix = final_library.to_string_lossy().into_owned();
    let rows = preview_migrate_source_prefix(&db, &old_prefix, &new_prefix).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].book_id, book_id);
    assert_eq!((rows[0].matched_pages, rows[0].missing_pages), (3, 0));

    let migrated = apply_migrate_source_prefix(&db, &old_prefix, &new_prefix, &[book_id.clone()]).unwrap();
    assert_eq!((migrated.updated_books, migrated.updated_chapters), (1, 2));
    assert!(read_page_raw(&db, &pages[0].id).is_ok());

    // 单独验证 `漫画` 前缀不会误匹配 `漫画2`
    let boundary_check = preview_migrate_source_prefix(&db, &old_library.to_string_lossy(), &new_prefix).unwrap();
    assert!(boundary_check.is_empty());
}
