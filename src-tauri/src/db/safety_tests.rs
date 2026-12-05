use super::{backup::*, repo_books::*, repo_workbench_sync::sync_page_regions_snapshot};
use crate::media::importer::{import_folder, import_images};
use crate::tests_final_audit::{png_bytes, tmp_fa};
use std::fs;

#[test]
fn paths_and_referenced_cache_are_protected() {
    let (root, paths, db) = tmp_fa("cache-refs");
    for name in [
        "C:sentinel.zip",
        "foo.zip:stream",
        "other.png",
        "../foo.zip",
        "NUL.zip",
    ] {
        assert!(validate_backup_filename(name).is_err());
    }
    assert!(db.checked_clean_target("../outside", "p").is_err());
    assert!(db.checked_clean_target("b", "C:outside").is_err());
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let file = paths.checked_clean_target(&a.id, "p").unwrap();
    fs::write(&file, b"precious").unwrap();
    assert!(import_images(&db, std::slice::from_ref(&file), "ja".into(), "skip".into()).is_err());
    let path = file.to_string_lossy().into_owned();
    db.write(move |c| {
        c.execute("UPDATE pages SET rel_path=?1", [path])?;
        Ok(())
    })
    .unwrap();
    assert!(db.checked_clean_target(&a.id, "p").is_err());
    assert!(delete_book(&db, a.id).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"precious");
    assert_eq!(list_books(&db).unwrap().len(), 1);
    drop(db);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn restore_requires_source_approval_and_preserves_previous_cache_in_snapshot() {
    let (root, paths, db) = tmp_fa("restore-sources");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let snap = create_backup(&db, false, "snapshot").unwrap();
    delete_book(&db, a.id).unwrap();
    fs::write(paths.clean_cache_dir.join("old.png"), b"precious").unwrap();
    let err = restore_backup_with_trust(&db, &snap.filename, None).unwrap_err();
    assert!(err.to_string().contains("NM_TRUST_SOURCES:"));
    assert!(list_books(&db).unwrap().is_empty());
    let token = err
        .to_string()
        .split("NM_TRUST_SOURCES:")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(token.len(), 64);
    assert!(restore_backup_with_trust(&db, &snap.filename, Some("wrong".into())).is_err());
    let result = restore_backup_with_trust(&db, &snap.filename, Some(token)).unwrap();
    assert!(!result.cache_restored && result.warning.is_some());
    assert!(!paths.clean_cache_dir.join("old.png").exists());
    let previous = list_backups(&paths)
        .unwrap()
        .into_iter()
        .find(|b| b.filename.starts_with("pre-restore-"))
        .unwrap();
    assert!(restore_backup(&db, &previous.filename).unwrap().cache_restored);
    assert_eq!(
        fs::read(paths.clean_cache_dir.join("old.png")).unwrap(),
        b"precious"
    );
    drop(db);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn foreign_snapshot_id_cannot_change_locked_page() {
    use super::models_workbench::CreateRegionInput;
    let (root, _, db) = tmp_fa("foreign-snapshot");
    let dir = root.join("manga");
    fs::create_dir(&dir).unwrap();
    for name in ["a.png", "b.png"] {
        fs::write(dir.join(name), png_bytes(8, 8, [1, 2, 3])).unwrap();
    }
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let mut forged = super::repo_workbench::create_region(
        &db,
        CreateRegionInput {
            page_id: pages[1].id.clone(),
            bbox_x: 0.1,
            bbox_y: 0.1,
            bbox_w: 0.3,
            bbox_h: 0.3,
            in_bubble: true,
            is_sfx: false,
            writing_mode: "vertical".into(),
            source_text: Some("original".into()),
            translated_text: None,
        },
    )
    .unwrap();
    super::repo_workbench_sync::set_page_locked(&db, pages[1].id.clone(), true).unwrap();
    forged.page_id = pages[0].id.clone();
    forged.source_text = "changed".into();
    assert!(sync_page_regions_snapshot(
        &db,
        pages[0].id.clone(),
        pages[0].updated_at.clone(),
        vec![forged]
    )
    .is_err());
    assert_eq!(
        super::repo_regions::list_page_regions(&db, &pages[1].id).unwrap()[0].source_text,
        "original"
    );
    drop(db);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn startup_does_not_create_empty_database_during_incomplete_recovery() {
    let (root, paths, db) = tmp_fa("recovery-marker");
    drop(db);
    let recovery = paths.root.join(".restore-recovery");
    fs::create_dir(&recovery).unwrap();
    // 独立的空数据根模拟主库已移出，避免依赖旧连接释放时机。
    let other = super::paths::AppPaths::from_root(root.join("other"), false).unwrap();
    fs::create_dir(other.root.join(".restore-recovery")).unwrap();
    assert!(super::DbManager::open(other.clone()).is_err());
    assert!(!other.db_file.exists());
    let _ = fs::remove_dir_all(root);
}

/// 审计故障注入：新库文件已换入、缓存尚未换入时失败。旧库与旧缓存必须完整回到原位，
/// 不得留下空库或恢复现场，且之后的写入仍然可用
#[test]
fn failed_swap_midway_restores_old_db_and_old_cache() {
    use std::io::Read;
    let (root, paths, db) = tmp_fa("swap-midway");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let precious = paths.clean_cache_dir.join(&a.id).join("old.png");
    fs::create_dir_all(precious.parent().unwrap()).unwrap();
    fs::write(&precious, b"precious-cache").unwrap();

    // 把含缓存的备份解压成暂存目录，再抽掉其中的缓存目录：新库换入后第二步改名必然失败
    let snap = create_backup(&db, true, "snap").unwrap();
    let stage = root.join("stage");
    let mut zip = zip::ZipArchive::new(fs::File::open(paths.backups_dir.join(&snap.filename)).unwrap()).unwrap();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let out = stage.join(entry.enclosed_name().unwrap());
        if entry.is_dir() {
            fs::create_dir_all(&out).unwrap();
            continue;
        }
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        fs::write(&out, buf).unwrap();
    }
    drop(zip);
    fs::remove_dir_all(stage.join("cache").join("clean")).unwrap();

    assert!(db.replace_staged(&stage, super::restore_swap::Trust::Confirmed(None)).is_err());
    assert_eq!(list_books(&db).unwrap().len(), 1, "旧库应已放回");
    assert_eq!(fs::read(&precious).unwrap(), b"precious-cache", "旧缓存应已放回");
    assert!(paths.db_file.metadata().unwrap().len() > 0, "不得留下空库");
    assert!(!paths.root.join(".restore-recovery").exists(), "回滚成功后不得残留恢复现场");
    // 回滚后应用必须还能正常读写
    let second = root.join("second.png");
    fs::write(&second, png_bytes(8, 8, [4, 5, 6])).unwrap();
    import_images(&db, &[second], "ja".into(), "skip".into()).unwrap();
    assert_eq!(list_books(&db).unwrap().len(), 2);
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 审计回归：缓存目录里混有 desktop.ini、Thumbs.db、崩溃遗留的临时文件时，
/// 带缓存的备份与恢复前留底仍须成功，且这些杂项不得进入备份包
#[test]
fn stray_files_in_clean_cache_do_not_break_backup_or_restore() {
    let (root, paths, db) = tmp_fa("cache-stray");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    let a = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let book_dir = paths.clean_cache_dir.join(&a.id);
    fs::create_dir_all(book_dir.join("page2").join("deep")).unwrap();
    fs::write(book_dir.join("page1.png"), b"png").unwrap();
    // 直接放在缓存根目录下的底图（三段路径）同样在白名单内，必须一并保留；更深一层的则超出白名单
    fs::write(paths.clean_cache_dir.join("legacy.png"), b"legacy").unwrap();
    fs::write(book_dir.join("page2").join("deep").join("x.png"), b"deep").unwrap();
    for stray in ["desktop.ini", "Thumbs.db", ".page1.abc.tmp.png"] {
        fs::write(book_dir.join(stray), b"stray").unwrap();
    }
    fs::write(paths.clean_cache_dir.join("desktop.ini"), b"stray").unwrap();

    let snap = create_backup(&db, true, "snap").unwrap();
    let mut zip = zip::ZipArchive::new(fs::File::open(paths.backups_dir.join(&snap.filename)).unwrap()).unwrap();
    let names: Vec<String> = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().to_owned()).collect();
    assert!(names.contains(&format!("cache/clean/{}/page1.png", a.id)) && names.iter().any(|n| n == "cache/clean/legacy.png"), "{names:?}");
    for stray in ["desktop.ini", "Thumbs.db", ".tmp.png", "deep/x.png"] {
        assert!(!names.iter().any(|n| n.contains(stray)), "{stray} 不得进入备份：{names:?}");
    }
    // 恢复前的留底走同一条打包路径
    assert!(restore_backup(&db, &snap.filename).unwrap().cache_restored);
    assert_eq!(fs::read(paths.clean_cache_dir.join(&a.id).join("page1.png")).unwrap(), b"png");
    assert_eq!(fs::read(paths.clean_cache_dir.join("legacy.png")).unwrap(), b"legacy");
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 审计 P0-C：恢复库里的书籍或页面 ID 不合法（盘符、路径分隔符等）时，必须在换库之前拒绝，
/// 否则按 ID 拼出的缓存路径会写越界
#[test]
fn restore_rejects_backup_with_unsafe_ids_before_swapping() {
    use std::io::{Read, Write};
    let (root, paths, db) = tmp_fa("restore-unsafe-ids");
    let original = root.join("original.png");
    fs::write(&original, png_bytes(8, 8, [1, 2, 3])).unwrap();
    import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
    let snap = create_backup(&db, false, "snap").unwrap();

    // 取出备份里的库，塞进一本 ID 为盘符相对路径的书，再原样打包回去
    let stage = root.join("tamper");
    let mut zip = zip::ZipArchive::new(fs::File::open(paths.backups_dir.join(&snap.filename)).unwrap()).unwrap();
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
    rusqlite::Connection::open(stage.join("library.sqlite")).unwrap().execute(
        "INSERT INTO books (id, title, source_type, source_path, language_hint, page_count, sfx_policy, created_at, updated_at)
         VALUES ('C:evil', 'x', 'folder', 'C:/tampered', 'ja', 0, 'skip', '', '')",
        [],
    ).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(paths.backups_dir.join("evil.zip")).unwrap());
    for name in names {
        w.start_file(&name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(&fs::read(stage.join(&name)).unwrap()).unwrap();
    }
    w.finish().unwrap();

    let err = restore_backup(&db, "evil.zip").unwrap_err();
    assert!(err.to_string().contains("非法书籍或页面 ID"), "{err}");
    assert_eq!(list_books(&db).unwrap().len(), 1, "原库不得被换掉");
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 书架里存在离线 NAS 来源时，写缓存不得去探测网络路径：修复前每页都会等到网络超时后报错
#[test]
fn offline_network_source_does_not_block_cache_writes() {
    let (root, _paths, db) = tmp_fa("offline-nas");
    let dir = root.join("manga");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("01.png"), png_bytes(8, 8, [1, 2, 3])).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    // 不可达的 NAS 路径：对它的任何文件访问都要等到网络超时
    db.write(move |c| {
        c.execute(
            "UPDATE books SET source_path=?1 WHERE id=?2",
            rusqlite::params![r"\\10.255.255.254\share\manga", book.id],
        )?;
        Ok(())
    })
    .unwrap();
    let started = std::time::Instant::now();
    let target = db.checked_clean_target("otherbook", "page").unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "不应探测网络路径");
    assert!(target.ends_with("page.png"));
    drop(db);
    let _ = fs::remove_dir_all(root);
}
