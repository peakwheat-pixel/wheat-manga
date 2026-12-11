use std::fs;
use std::path::Path;

use image::RgbImage;

use crate::db::paths::AppPaths;
use crate::db::repo_books::{list_pages, NewPageInput};
use crate::db::repo_books_meta::create_book;
use crate::db::repo_chapters::{insert_scanned_chapter, NewChapterInput};
use crate::db::repo_workbench::set_page_locked;
use crate::db::DbManager;
use crate::export::quick_file::{
    read_import_text_file, write_safe_file_bytes, MAX_QUICK_EXPORT_BYTES, MAX_TEXT_EXCHANGE_BYTES,
};
use crate::export::types::ExportTarget;
use crate::media::importer::import_folder;
use crate::media::thumb::read_or_create_page_thumb;
use crate::pipeline::brush_ops::{restore_clean_brush_sync, BrushStrokePoint};

#[test]
fn test_restore_clean_brush_copies_raw_pixels_and_respects_page_lock() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1b-brush");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(40, 40, image::Rgb([30, 60, 90])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // 写入全白擦除底图模拟 LaMa 误擦
    let clean_dest = db.checked_clean_target(&book.id, &page.id).unwrap();
    RgbImage::from_pixel(40, 40, image::Rgb([255, 255, 255])).save(&clean_dest).unwrap();
    db.write({
        let pid = page.id.clone();
        let rel = format!("cache/clean/{}/{}.png", book.id, page.id);
        move |conn| {
            conn.execute("UPDATE pages SET clean_image_path = ?1 WHERE id = ?2", rusqlite::params![rel, pid])?;
            Ok(())
        }
    }).unwrap();

    let updated = restore_clean_brush_sync(
        &db,
        &page.id,
        &[BrushStrokePoint { x: 0.25, y: 0.25 }, BrushStrokePoint { x: 0.5, y: 0.25 }],
        0.08,
    )
    .unwrap();
    assert_ne!(updated.updated_at, page.updated_at);

    let result_img = image::open(&clean_dest).unwrap().to_rgb8();
    assert_eq!(result_img.get_pixel(10, 10).0, [30, 60, 90]);
    assert_eq!(result_img.get_pixel(18, 10).0, [30, 60, 90]);
    assert_eq!(result_img.get_pixel(39, 39).0, [255, 255, 255]);

    set_page_locked(&db, page.id.clone(), true).unwrap();
    assert!(restore_clean_brush_sync(&db, &page.id, &[BrushStrokePoint { x: 0.9, y: 0.9 }], 0.05).is_err());
}

#[test]
fn test_thumbnail_generation_caches_and_bounds_dimensions() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1b-thumb");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(600, 900, image::Rgb([40, 120, 200])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    let first = read_or_create_page_thumb(&db, &page.id).unwrap();
    assert_eq!(first.mime, "image/jpeg");
    let thumb_path = paths.checked_thumb_target(&book.id, &page.id).unwrap();
    assert!(thumb_path.is_file());
    let decoded = image::load_from_memory(&first.bytes).unwrap();
    assert!(decoded.width() <= 280 && decoded.height() == 280);

    fs::remove_file(src.join("01.png")).unwrap();
    let second = read_or_create_page_thumb(&db, &page.id).unwrap();
    assert_eq!(second.bytes, first.bytes);
}

#[test]
fn test_quick_file_export_and_collection_chapter_safety() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1b-export");
    let data_dir = root.join("appdata");
    let out_dir = root.join("exports");
    let manga_dir = root.join("manga_src");
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&manga_dir).unwrap();
    let img_path = manga_dir.join("01.png");
    RgbImage::from_pixel(16, 16, image::Rgb([1, 2, 3])).save(&img_path).unwrap();

    let paths = AppPaths::from_root(data_dir.clone(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let col = create_book(&db, "合集".into(), "ja".into(), "skip".into(), None, None).unwrap();
    insert_scanned_chapter(&db, NewChapterInput {
        id: uuid::Uuid::new_v4().to_string(),
        book_id: col.id.clone(),
        title: "第1话".into(),
        source_type: "folder".into(),
        source_path: manga_dir.to_string_lossy().into_owned(),
        pages: vec![NewPageInput {
            id: uuid::Uuid::new_v4().to_string(),
            page_index: 0,
            rel_path: "01.png".into(),
            width: 16,
            height: 16,
            is_webtoon_strip: false,
        }],
    }).unwrap();

    let write_bytes = |path: &Path, bytes: &[u8], max| {
        let target = ExportTarget::capture(path.to_path_buf())?;
        write_safe_file_bytes(&db, &target, bytes, max)
    };
    let out_png = out_dir.join("page1.png");
    assert_eq!(write_bytes(&out_png, b"\x89PNG\r\n\x1a\n123", MAX_QUICK_EXPORT_BYTES).unwrap(), 11);
    assert_eq!(fs::read(&out_png).unwrap(), b"\x89PNG\r\n\x1a\n123");

    assert!(write_bytes(&data_dir.join("evil.png"), b"abc", MAX_QUICK_EXPORT_BYTES).is_err());
    assert!(write_bytes(&img_path, b"overwrite", MAX_QUICK_EXPORT_BYTES).is_err());

    let txt_path = out_dir.join("proofread.txt");
    let mut with_bom = b"\xEF\xBB\xBF".to_vec();
    with_bom.extend_from_slice("测试译文\n".as_bytes());
    write_bytes(&txt_path, &with_bom, MAX_TEXT_EXCHANGE_BYTES).unwrap();
    assert_eq!(read_import_text_file(&txt_path).unwrap(), "测试译文\n");
}
