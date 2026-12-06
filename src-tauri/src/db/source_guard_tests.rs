//! 来源结论缓存（P0-A 修复的性能回归）的反例固化

use std::fs;
use std::io::{Read, Write};
use std::time::Instant;

use crate::db::repo_books::delete_book;
use crate::db::backup::restore_backup;
use crate::media::importer::import_images;
use crate::tests_final_audit::{png_bytes, tmp_fa};

/// 「全库来源都不在缓存目录里」只算一次：此前每保存一页底图都对全库每页来源做路径规范化，
/// 一万页的书架每页要多等近一秒
#[test]
fn clean_source_set_is_verified_once_not_per_page() {
    let (root, _, db) = tmp_fa("overlap-once");
    let dir = root.join("sources");
    fs::create_dir_all(&dir).unwrap();
    let mut pages = Vec::new();
    for i in 0..5_000 {
        let path = dir.join(format!("{i:05}.png"));
        fs::write(&path, png_bytes(8, 8, [1, 2, 3])).unwrap();
        pages.push(path);
    }
    import_images(&db, &pages, "ja".into(), "skip".into()).unwrap();

    let started = Instant::now();
    db.checked_clean_target("otherbook", "page1").unwrap();
    let first = started.elapsed();
    let started = Instant::now();
    for i in 0..20 {
        db.checked_clean_target("otherbook", &format!("page{i}")).unwrap();
    }
    let cached = started.elapsed() / 20;
    assert!(cached * 50 < first, "后续保存应直接复用结论：首次 {first:?}，之后 {cached:?}");
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 结论曾是「干净」之后，只要来源集合变化就必须重新核对：
/// 出现指向缓存目录的来源时，写缓存与删缓存重新回到逐页精确检查
#[test]
fn overlap_conclusion_is_rechecked_after_sources_change() {
    let (root, _, db) = tmp_fa("overlap-recheck");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let clean = db.checked_clean_target(&a.id, "p1").unwrap();
    fs::write(&clean, b"precious").unwrap();

    // 导入落库让结论作废；随后模拟外部改动：新书的一页直接指向了缓存里的底图
    let second = root.join("second.png");
    fs::write(&second, png_bytes(8, 8, [4, 5, 6])).unwrap();
    let b = import_images(&db, std::slice::from_ref(&second), "ja".into(), "skip".into()).unwrap();
    let (rel, bid) = (clean.to_string_lossy().to_string(), b.id.clone());
    db.write(move |c| {
        c.execute("UPDATE pages SET rel_path = ?1 WHERE book_id = ?2", rusqlite::params![rel, bid])?;
        Ok(())
    })
    .unwrap();

    let err = db.checked_clean_target(&a.id, "p1").err().expect("被引用的底图不得覆盖");
    assert!(err.to_string().contains("仍被书架作为原件引用"), "{err}");
    assert!(delete_book(&db, a.id.clone()).is_err(), "删缓存目录同样被拒绝");
    db.checked_clean_target(&a.id, "p2").expect("未被引用的页照常放行");
    assert_eq!(fs::read(&clean).unwrap(), b"precious");

    // 删掉这本书后重新核对，缓存目录恢复可用
    delete_book(&db, b.id).unwrap();
    db.checked_clean_target(&a.id, "p1").unwrap();
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 取出备份里的库、用 `tamper` 修改后原样打包，返回新包的文件名
fn tampered_backup(root: &std::path::Path, zip_path: &std::path::Path, tamper: impl FnOnce(&rusqlite::Connection)) -> String {
    let stage = root.join("tamper");
    let mut zip = zip::ZipArchive::new(fs::File::open(zip_path).unwrap()).unwrap();
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let name = entry.name().to_owned();
        let out = stage.join(entry.enclosed_name().unwrap());
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        fs::write(&out, &buf).unwrap();
        names.push(name);
    }
    drop(zip);
    tamper(&rusqlite::Connection::open(stage.join("library.sqlite")).unwrap());
    let mut w = zip::ZipWriter::new(fs::File::create(zip_path).unwrap());
    for name in names {
        w.start_file(&name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(&fs::read(stage.join(&name)).unwrap()).unwrap();
    }
    w.finish().unwrap();
    zip_path.file_name().unwrap().to_string_lossy().to_string()
}

/// 整库恢复不会把「引用了缓存文件的库」换进来：这样的备份在换库之前就被拒绝，旧库与旧缓存原样保留
#[test]
fn backup_whose_sources_point_into_cache_is_rejected() {
    let (root, paths, db) = tmp_fa("overlap-restore");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, std::slice::from_ref(&original), "ja".into(), "skip".into()).unwrap();
    let clean = db.checked_clean_target(&a.id, "p1").unwrap();
    fs::write(&clean, b"precious").unwrap();
    let snap = crate::db::backup::create_backup(&db, false, "snap").unwrap();

    // 备份里的库换成另一种内容：这一页的来源改为缓存里的底图
    let rel = clean.to_string_lossy().to_string();
    let name = tampered_backup(&root, &paths.backups_dir.join(&snap.filename), move |c| {
        c.execute("UPDATE pages SET rel_path = ?1", [&rel]).unwrap();
    });
    let err = restore_backup(&db, &name).unwrap_err();
    assert!(err.to_string().contains("不能将应用可替换的缓存"), "{err}");
    assert_eq!(fs::read(&clean).unwrap(), b"precious", "被拒绝的恢复不得改动缓存");
    assert_eq!(crate::db::repo_books::list_books(&db).unwrap().len(), 1, "旧库原样保留");
    assert!(!paths.root.join(".restore-recovery").exists());
    db.checked_clean_target(&a.id, "p1").unwrap();
    drop(db);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn deleting_backup_preserves_legacy_book_archive() {
    use crate::db::backup::{create_backup, delete_backup};
    use crate::db::repo_books::{insert_imported_book, NewBookInput, NewPageInput};
    use crate::media::reader::read_page_raw;

    let (root, paths, db) = tmp_fa("legacy-backup-source");
    let archive = paths.backups_dir.join("manga.zip");
    let bytes = png_bytes(8, 8, [1, 2, 3]);
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file("01.png", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(&bytes).unwrap();
    drop(zip.finish().unwrap());

    // 模拟旧版尚未限制导入目录时留下的书架引用。
    insert_imported_book(&db, NewBookInput {
        id: "legacy-book".into(),
        title: "旧版书籍".into(),
        source_type: "zip".into(),
        source_path: archive.to_str().unwrap().into(),
        language_hint: "ja".into(),
        sfx_policy: "skip".into(),
        pages: vec![NewPageInput {
            id: "legacy-page".into(), page_index: 0, rel_path: "01.png".into(),
            width: 8, height: 8, is_webtoon_strip: false,
        }],
    }).unwrap();
    db.checked_clean_target("legacy-book", "legacy-page").unwrap();
    assert_eq!(read_page_raw(&db, "legacy-page").unwrap().bytes, bytes);

    let err = delete_backup(&db, "manga.zip").unwrap_err();
    assert!(err.to_string().contains("仍被书架作为原件引用"), "{err}");
    assert_eq!(read_page_raw(&db, "legacy-page").unwrap().bytes, bytes);

    let backup = create_backup(&db, false, "snapshot").unwrap();
    delete_backup(&db, &backup.filename).unwrap();
    assert!(!paths.backups_dir.join(backup.filename).exists());
    drop(db);
    let _ = fs::remove_dir_all(root);
}
