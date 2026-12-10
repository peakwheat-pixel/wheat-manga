//! G7 审核修复回归（导出）：导出会话空闲回收（NM-015）、归属标记写失败时清理（NM-050）、
//! 提交前核对目标文件（NM-049）、回滚失败时告知备份位置（NM-048）、路径令牌（NM-052）。

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::ai::engine_hub::EngineHub;
use crate::db::pool::DbManager;
use crate::db::repo_books::list_pages;
use crate::error::AppError;
use crate::export::path_grant::PathGrants;
use crate::export::quick_file::{write_safe_file_bytes, MAX_QUICK_EXPORT_BYTES};
use crate::export::replace::safe_replace_file_with;
use crate::export::session_reclaim::EXPORT_SESSION_IDLE_TIMEOUT;
use crate::export::staging::write_owner_marker;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_images;
use crate::state::AppState;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn app_state(db: &Arc<DbManager>) -> AppState {
    AppState {
        db: db.clone(),
        model_registry: Arc::new(RwLock::new(Vec::new())),
        engine_hub: Arc::new(EngineHub::new()),
        pipeline_cancel: Arc::new(AtomicBool::new(false)),
        pipeline_lock: Arc::new(Mutex::new(())),
        pipeline_lock_holder: Arc::new(RwLock::new(None)),
        export_manager: Arc::new(ExportManager::new()),
    }
}

fn zip_input(book_id: &str, out: &Path) -> BeginExportInput {
    BeginExportInput {
        book_id: book_id.into(),
        export_format: "zip".into(),
        image_format: "png".into(),
        output_path: out.to_string_lossy().to_string(),
        upscale_enabled: false,
        include_text: false,
    }
}

/// 一页的书，返回 (book_id, page_id)
fn single_page_book(root: &Path, db: &Arc<DbManager>, tag: &str) -> (String, String) {
    let src = root.join(format!("{tag}-src"));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("01.png"), png_bytes(16, 16, [7, 8, 9])).unwrap();
    let book = import_images(db, &[src.join("01.png")], "ja".into(), "skip".into()).unwrap();
    let page = list_pages(db, &book.id).unwrap().remove(0);
    (book.id, page.id)
}

#[test]
fn export_session_lease_reclaimed_after_timeout() {
    let (root, paths, db) = tmp_fa("g7-lease-reclaim");
    let (book_id, page_id) = single_page_book(&root, &db, "lease");
    let state = app_state(&db);
    let mgr = &state.export_manager;
    let out = root.join("book.zip");

    // 开始之后既不 finalize 也不 cancel（界面被卸载时的状态）
    let sid = mgr.begin_with_lease(&db, zip_input(&book_id, &out), state.acquire_export().unwrap()).unwrap();
    let staging_dir = paths.root.join("export-staging").join(format!("nmv2-export-{sid}"));
    assert!(staging_dir.join(".owner").is_file(), "暂存目录与归属标记应已建立");
    assert!(state.try_acquire_lock("测试", "测试").is_err(), "会话生存期间导出锁被占着");

    assert_eq!(mgr.reclaim_idle_sessions(Instant::now()), 0, "还没到空闲阈值，不动它");
    assert!(state.try_acquire_lock("测试", "测试").is_err());

    // 推进超时逻辑
    let later = Instant::now() + EXPORT_SESSION_IDLE_TIMEOUT + Duration::from_secs(1);
    assert_eq!(mgr.reclaim_idle_sessions(later), 1);
    assert!(state.try_acquire_lock("测试", "测试").is_ok(), "会话回收后导出锁必须释放");
    assert!(mgr.get_session_entry(&sid).is_err(), "回收后的会话不可再用");
    assert!(!staging_dir.exists(), "暂存目录随会话清理");

    // 正在封装的会话不回收：它还会自己走到提交点
    let sid = mgr.begin_with_lease(&db, zip_input(&book_id, &out), state.acquire_export().unwrap()).unwrap();
    mgr.append_page(&db, &sid, 0, page_id, 16, 16, png_bytes(16, 16, [7, 8, 9]), None).unwrap();
    let entry = mgr.get_session_entry(&sid).unwrap();
    let _job = mgr.begin_finalize(&entry).unwrap();
    assert_eq!(mgr.reclaim_idle_sessions(later), 0);
    assert!(state.try_acquire_lock("测试", "测试").is_err(), "封装中的会话仍持有导出锁");
    mgr.cancel_session(&sid);
    drop(entry);
    assert!(state.try_acquire_lock("测试", "测试").is_ok());
}

#[test]
fn export_begin_cleans_dir_on_owner_write_failure() {
    let (root, _paths, _db) = tmp_fa("g7-owner-write-failure");
    let tmp_dir = root.join("export-staging").join("nmv2-export-test");
    fs::create_dir_all(&tmp_dir).unwrap();
    // 让 .owner 写不进去：同名位置先占一个目录
    fs::create_dir(tmp_dir.join(".owner")).unwrap();
    assert!(write_owner_marker(&tmp_dir, "test").is_err(), "写不进归属标记必须报错");
    assert!(!tmp_dir.exists(), "报错前必须删掉刚建的暂存目录，否则启动清理永远不会回收它");

    // 正常路径：标记写入，目录保留
    fs::create_dir_all(&tmp_dir).unwrap();
    write_owner_marker(&tmp_dir, "test").unwrap();
    assert_eq!(fs::read_to_string(tmp_dir.join(".owner")).unwrap(), "test");
}

#[test]
fn export_refuses_target_created_after_begin() {
    let (root, _paths, db) = tmp_fa("g7-target-changed");
    let (book_id, page_id) = single_page_book(&root, &db, "target");
    let mgr = ExportManager::new();
    let img = png_bytes(16, 16, [7, 8, 9]);
    let out = root.join("late.zip");

    // 保存对话框确认之后、提交之前，别的程序在目标位置创建了文件
    let sid = mgr.begin_session(&db, zip_input(&book_id, &out)).unwrap();
    fs::write(&out, b"third party").unwrap();
    mgr.append_page(&db, &sid, 0, page_id.clone(), 16, 16, img.clone(), None).unwrap();
    let err = mgr.finalize_session(&db, &sid).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("另存"), "{err}");
    assert_eq!(fs::read(&out).unwrap(), b"third party", "第三方文件不得被覆盖");
    assert!(
        !fs::read_dir(&*root).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("late.tmp.")),
        "被拒绝的暂存成品应清理"
    );

    // 会话开始前就存在的目标：用户已确认覆盖，照常替换成新成品
    let kept = root.join("kept.zip");
    fs::write(&kept, b"old version").unwrap();
    let sid = mgr.begin_session(&db, zip_input(&book_id, &kept)).unwrap();
    mgr.append_page(&db, &sid, 0, page_id, 16, 16, img, None).unwrap();
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 1);
    assert!(fs::read(&kept).unwrap().starts_with(b"PK"), "目标应已被替换成导出的 ZIP");
}

#[test]
fn export_rollback_failure_reports_backup_path() {
    let (root, _paths, _db) = tmp_fa("g7-rollback");
    let dest = root.join("book.zip");
    fs::write(&dest, b"old").unwrap();
    let tmp = root.join("book.tmp.new");
    fs::write(&tmp, b"new").unwrap();

    // 第 1 次（备份）照常执行；第 2 次（替换）与第 3 次（回滚）都失败
    let calls = Cell::new(0);
    let err = safe_replace_file_with(&tmp, &dest, |from, to| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            fs::rename(from, to)
        } else {
            Err(io::Error::other("synthetic failure"))
        }
    })
    .err()
    .expect("替换失败必须报错");
    let backup: PathBuf = fs::read_dir(&*root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains("nmv2-bak-"))
        .expect("回滚失败时原文件留在备份位置");
    let msg = err.to_string();
    assert!(msg.contains(backup.to_string_lossy().as_ref()), "错误信息必须写明备份文件的位置: {msg}");
    assert_eq!(fs::read(&backup).unwrap(), b"old");
    assert!(!dest.exists() && !tmp.exists());

    // 回滚成功：原文件回原位、临时成品清理、不残留备份
    fs::remove_file(&backup).unwrap();
    fs::write(&dest, b"old").unwrap();
    fs::write(&tmp, b"new again").unwrap();
    let calls = Cell::new(0);
    let err = safe_replace_file_with(&tmp, &dest, |from, to| {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            Err(io::Error::other("synthetic failure"))
        } else {
            fs::rename(from, to)
        }
    })
    .err()
    .expect("替换失败必须报错");
    assert!(err.to_string().contains("synthetic failure"), "{err}");
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert!(!tmp.exists());
    assert!(!fs::read_dir(&*root).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains("nmv2-bak-")));

    // 一切正常：替换成功，旧版备份被清掉
    fs::write(&tmp, b"final").unwrap();
    safe_replace_file_with(&tmp, &dest, |from, to| fs::rename(from, to)).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"final");
    let files = fs::read_dir(&*root).unwrap().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).count();
    assert_eq!(files, 1, "目录里只剩成品本身");
}

#[test]
fn export_path_tokens_are_single_use() {
    let (root, _paths, db) = tmp_fa("g7-path-token");
    let target = root.join("page.png");
    let grants = PathGrants::default();

    // command 里的两步：用令牌换出路径，再落盘
    let token = grants.issue_write(target.clone(), Instant::now());
    let path = grants.take_write(&token, Instant::now()).unwrap();
    write_safe_file_bytes(&db, &path, &png_bytes(8, 8, [1, 2, 3]), MAX_QUICK_EXPORT_BYTES).unwrap();
    assert!(target.is_file());

    // 令牌一次性：重放拿不到路径
    assert!(matches!(grants.take_write(&token, Instant::now()), Err(AppError::Validation(_))));
    // 过期、伪造的令牌同样拿不到
    let expiring = grants.issue_write(target.clone(), Instant::now());
    assert!(grants.take_write(&expiring, Instant::now() + Duration::from_secs(11 * 60)).is_err());
    assert!(grants.take_write("not-a-token", Instant::now()).is_err());
    assert!(!root.join("other.png").exists());
}
