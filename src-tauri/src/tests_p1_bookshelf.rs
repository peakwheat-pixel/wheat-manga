use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use image::{ImageFormat, RgbImage};
use rusqlite::Connection;

use crate::db::paths::AppPaths;
use crate::db::repo_books::{get_book_summary, list_books, list_pages};
use crate::db::repo_books_meta::{
    create_book, get_or_create_quick_workspace, promote_quick_workspace, reset_quick_workspace,
    update_book_meta,
};
use crate::db::repo_chapters::{delete_chapter, list_book_chapters, rename_chapter, reorder_chapters};
use crate::db::repo_tags::{delete_tag, list_tags, upsert_tag};
use crate::db::schema::init_schema_and_seeds;
use crate::db::DbManager;
use crate::media::importer_scan::{import_chapter_to_book, import_dropped_paths};
use crate::media::reader::read_page_raw;

fn png_bytes(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), ImageFormat::Png).unwrap();
    buf
}

fn make_zip(path: &Path, entries: &[(&str, [u8; 3])]) {
    let mut w = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, rgb) in entries {
        w.start_file(*name, opts).unwrap();
        w.write_all(&png_bytes(12, 16, *rgb)).unwrap();
    }
    w.finish().unwrap();
}

#[test]
fn test_legacy_db_idempotent_migration_preserves_data() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1-migrate");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let conn = Connection::open(&paths.db_file).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE books (
          id TEXT PRIMARY KEY, title TEXT NOT NULL,
          source_type TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images')),
          source_path TEXT NOT NULL UNIQUE, language_hint TEXT NOT NULL DEFAULT 'auto',
          page_count INTEGER NOT NULL DEFAULT 0, cover_page_id TEXT,
          sfx_policy TEXT NOT NULL DEFAULT 'skip', created_at TEXT NOT NULL, updated_at TEXT NOT NULL
        );
        CREATE TABLE pages (
          id TEXT PRIMARY KEY, book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
          page_index INTEGER NOT NULL, rel_path TEXT NOT NULL, width INTEGER NOT NULL DEFAULT 0,
          height INTEGER NOT NULL DEFAULT 0, is_webtoon_strip INTEGER NOT NULL DEFAULT 0,
          status TEXT NOT NULL DEFAULT 'pending', translate_status TEXT NOT NULL DEFAULT 'pending',
          inpaint_status TEXT NOT NULL DEFAULT 'pending', error_stage TEXT, error_message TEXT,
          page_locked INTEGER NOT NULL DEFAULT 0, is_trashed INTEGER NOT NULL DEFAULT 0,
          clean_image_path TEXT, updated_at TEXT NOT NULL, UNIQUE(book_id, page_index)
        );
        INSERT INTO books VALUES ('legacy-b1', '旧卷', 'folder', 'C:/legacy', 'ja', 1, 'legacy-p1', 'skip', 't1', 't1');
        INSERT INTO pages (id, book_id, page_index, rel_path, width, height, updated_at) VALUES ('legacy-p1', 'legacy-b1', 0, '01.png', 100, 120, 't1');
        "#,
    ).unwrap();
    init_schema_and_seeds(&conn).unwrap();
    // 幂等二次执行不得报错
    init_schema_and_seeds(&conn).unwrap();
    drop(conn);

    let db = DbManager::open(paths).unwrap();
    let books = list_books(&db).unwrap();
    assert_eq!(books.len(), 1);
    assert_eq!(books[0].title, "旧卷");
    assert_eq!(books[0].description, "");
    assert!(!books[0].is_quick_workspace);
    assert_eq!(books[0].chapter_count, 1);

    let chapters = list_book_chapters(&db, "legacy-b1").unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "旧卷");
    assert_eq!(chapters[0].page_count, 1);

    let pages = list_pages(&db, "legacy-b1").unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].chapter_id.as_deref(), Some(chapters[0].id.as_str()));

    // 再次打开数据库触发幂等迁移，不得重复创建章节
    drop(db);
    let db2 = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    assert_eq!(list_book_chapters(&db2, "legacy-b1").unwrap().len(), 1);
}

#[test]
fn test_mixed_source_chapters_reorder_and_delete_reindex() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1-chapters");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths).unwrap());

    let ch1_dir = root.join("ch1");
    fs::create_dir_all(&ch1_dir).unwrap();
    fs::write(ch1_dir.join("01.png"), png_bytes(10, 10, [10, 20, 30])).unwrap();
    fs::write(ch1_dir.join("02.png"), png_bytes(10, 10, [40, 50, 60])).unwrap();

    let ch2_zip = root.join("ch2.zip");
    make_zip(&ch2_zip, &[("01.png", [200, 10, 10])]);

    let book = create_book(&db, "混合章节漫画".into(), "ja".into(), "skip".into(), Some("简介".into()), None).unwrap();
    let c1 = import_chapter_to_book(&db, book.id.clone(), "第 1 话".into(), "folder".into(), vec![ch1_dir.to_string_lossy().into()]).unwrap();
    let c2 = import_chapter_to_book(&db, book.id.clone(), "第 2 话".into(), "zip".into(), vec![ch2_zip.to_string_lossy().into()]).unwrap();
    assert_eq!(list_pages(&db, &book.id).unwrap().len(), 3);

    // 验证文件夹与 ZIP 混源读图均正常工作
    let pages = list_pages(&db, &book.id).unwrap();
    assert_eq!(read_page_raw(&db, &pages[0].id).unwrap().bytes, png_bytes(10, 10, [10, 20, 30]));
    assert_eq!(read_page_raw(&db, &pages[2].id).unwrap().bytes, png_bytes(12, 16, [200, 10, 10]));

    // 重排：[c2, c1]，page_index 两段式重编号为 0..2 且第 0 页变为 ZIP 章节页
    reorder_chapters(&db, book.id.clone(), vec![c2.id.clone(), c1.id.clone()]).unwrap();
    let reordered = list_pages(&db, &book.id).unwrap();
    assert_eq!(reordered.iter().map(|p| p.page_index).collect::<Vec<_>>(), vec![0, 1, 2]);
    assert_eq!(reordered[0].chapter_id.as_deref(), Some(c2.id.as_str()));

    rename_chapter(&db, c1.id.clone(), "第 1 话 修订".into()).unwrap();
    assert_eq!(list_book_chapters(&db, &book.id).unwrap()[1].title, "第 1 话 修订");

    // 删除 c2 后，c1 的两页应重新连续编号为 0, 1，且 cover_page_id 同步切换
    delete_chapter(&db, c2.id).unwrap();
    let after_del = list_pages(&db, &book.id).unwrap();
    assert_eq!(after_del.iter().map(|p| p.page_index).collect::<Vec<_>>(), vec![0, 1]);
    let b_after = get_book_summary(&db, &book.id).unwrap().unwrap();
    assert_eq!(b_after.page_count, 2);
    assert_eq!(b_after.cover_page_id.as_deref(), Some(after_del[0].id.as_str()));
}

#[test]
fn test_tags_cascade_quick_workspace_and_drop_routing() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1-tags-drop");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths).unwrap());

    let t1 = upsert_tag(&db, None, "日漫".into(), "#2563eb".into()).unwrap();
    let t2 = upsert_tag(&db, None, "精修中".into(), "#16a34a".into()).unwrap();
    assert_eq!(list_tags(&db).unwrap().len(), 2);

    let ws = get_or_create_quick_workspace(&db).unwrap();
    assert!(ws.is_quick_workspace);
    let img_a = root.join("a.png");
    let img_b = root.join("b.png");
    fs::write(&img_a, png_bytes(8, 8, [1, 2, 3])).unwrap();
    fs::write(&img_b, png_bytes(8, 8, [4, 5, 6])).unwrap();

    // 拖拽散图追加到快速工作区
    let ws_loaded = import_dropped_paths(
        &db,
        vec![img_a.to_string_lossy().into(), img_b.to_string_lossy().into()],
        "ja".into(),
        "skip".into(),
        Some(ws.id.clone()),
        Some("临时批次".into()),
    ).unwrap();
    assert_eq!(ws_loaded.page_count, 2);

    // 转存到书架并绑定标签
    let promoted = promote_quick_workspace(&db, "转存漫画".into(), "ja".into(), "skip".into(), vec![t1.id.clone(), t2.id.clone()]).unwrap();
    assert!(!promoted.is_quick_workspace);
    assert_eq!(promoted.tags.len(), 2);

    // 删除标签后自动级联清理 book_tags
    delete_tag(&db, t1.id).unwrap();
    let updated_book = get_book_summary(&db, &promoted.id).unwrap().unwrap();
    assert_eq!(updated_book.tags.len(), 1);
    assert_eq!(updated_book.tags[0].id, t2.id);

    // 更新元数据 + 重建空快速工作区 + 重置快速工作区
    let edited = update_book_meta(&db, promoted.id.clone(), "新标题".into(), "ko".into(), "translate".into(), Some("已改".into()), Some(vec![]), None).unwrap();
    assert_eq!(edited.title, "新标题");
    assert!(edited.tags.is_empty());

    let new_ws = get_or_create_quick_workspace(&db).unwrap();
    assert_ne!(new_ws.id, promoted.id);
    let reset_ws = reset_quick_workspace(&db).unwrap();
    assert_eq!(reset_ws.page_count, 0);

    // 拖拽 ZIP 直接成书，应自动生成 1 个默认章节并绑定页面
    let drop_zip = root.join("dropped.zip");
    make_zip(&drop_zip, &[("p1.png", [7, 8, 9])]);
    let dropped_book = import_dropped_paths(&db, vec![drop_zip.to_string_lossy().into()], "auto".into(), "skip".into(), None, None).unwrap();
    assert_eq!(dropped_book.source_type, "zip");
    assert_eq!(dropped_book.page_count, 1);
    assert_eq!(dropped_book.chapter_count, 1);
    let drop_chs = list_book_chapters(&db, &dropped_book.id).unwrap();
    assert_eq!(drop_chs.len(), 1);
    assert_eq!(list_pages(&db, &dropped_book.id).unwrap()[0].chapter_id.as_deref(), Some(drop_chs[0].id.as_str()));
}
