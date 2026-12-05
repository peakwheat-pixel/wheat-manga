//! 第七轮：来源提交屏障的反例固化。P1-A（导入扫描期竞态）与 P1-D（备份跨代混合）的修复都依赖
//! 「整段操作持有同一把来源提交锁」：这里验证各入口确实在屏障内，不取锁的写法会在持锁期间提前完成

use std::fs;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use crate::db::backup::{create_backup, delete_backup};
use crate::db::repo_books::{delete_book, list_books};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::{import_archive, import_folder, import_images};
use crate::media::importer_pdf::import_pdf;
use crate::tests_final_audit::{png_bytes, tmp_fa};
use crate::tests_final_audit_r6_pdf::{build_pdf, square_page};

/// 主线程先持有来源提交锁 250ms。`op` 只有在这把锁释放之后才允许完成：
/// 不取锁的写法会提前完成并让断言失败；取锁的写法无论调度多慢都不会误报
fn runs_inside_source_barrier<T: Send + 'static>(
    db: &Arc<DbManager>,
    op: impl FnOnce() -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let guard = db.lock_source_commit();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(op());
    });
    std::thread::sleep(Duration::from_millis(250));
    assert!(rx.try_recv().is_err(), "持锁期间操作不得提前完成");
    drop(guard);
    rx.recv_timeout(Duration::from_secs(60)).expect("操作在锁释放后仍未结束，可能存在死锁")
}

fn sample_png() -> Vec<u8> {
    png_bytes(8, 8, [1, 2, 3])
}

fn zip_bytes() -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    w.start_file("01.png", zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(&sample_png()).unwrap();
    w.finish().unwrap().into_inner()
}

/// 四个导入入口从扫描开始就持有来源提交锁：另一本书的删除与缓存清理只能排在前头或后头，
/// 不会插在「已扫描、未落库」之间
#[test]
fn test_r7_p1_a_import_entries_run_inside_source_barrier() {
    let (root, _, db) = tmp_fa("r7-import-barrier");
    let dir = root.join("folder");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("01.png"), sample_png()).unwrap();
    let image = root.join("single.png");
    fs::write(&image, sample_png()).unwrap();
    let archive = root.join("book.zip");
    fs::write(&archive, zip_bytes()).unwrap();
    let pdf = root.join("page.pdf");
    drop(build_pdf(&pdf, &square_page(b"q 8 0 0 8 0 0 cm /Im0 Do Q")));

    let d = db.clone();
    let src = dir.clone();
    runs_inside_source_barrier(&db, move || import_folder(&d, &src, "ja".into(), "skip".into())).unwrap();
    let d = db.clone();
    let src = vec![image];
    runs_inside_source_barrier(&db, move || import_images(&d, &src, "ja".into(), "skip".into())).unwrap();
    let d = db.clone();
    let src = archive;
    runs_inside_source_barrier(&db, move || import_archive(&d, &src, "ja".into(), "skip".into())).unwrap();
    let d = db.clone();
    let src = pdf;
    runs_inside_source_barrier(&db, move || import_pdf(&d, &src, "ja".into(), "skip".into())).unwrap();
    assert_eq!(list_books(&db).unwrap().len(), 4);
    drop(db);
    let _ = fs::remove_dir_all(root);
}

/// 整库备份与删书、删备份都在同一把来源提交锁内：备份不会落在「底图已保存、页记录尚未更新」的窗口里
/// 取到跨代混合的快照，删除操作也不会与备份中的缓存复制交错
#[test]
fn test_r7_p1_d_backup_and_deletes_run_inside_source_barrier() {
    let (root, paths, db) = tmp_fa("r7-backup-barrier");
    let image = root.join("one.png");
    fs::write(&image, sample_png()).unwrap();
    let book = import_images(&db, std::slice::from_ref(&image), "ja".into(), "skip".into()).unwrap();

    let d = db.clone();
    let snap = runs_inside_source_barrier(&db, move || create_backup(&d, true, "snap")).unwrap();
    let d = db.clone();
    let name = snap.filename.clone();
    runs_inside_source_barrier(&db, move || delete_backup(&d, &name)).unwrap();
    assert!(!paths.backups_dir.join(&snap.filename).exists());
    let d = db.clone();
    runs_inside_source_barrier(&db, move || delete_book(&d, book.id.clone())).unwrap();
    assert!(list_books(&db).unwrap().is_empty());
    drop(db);
    let _ = fs::remove_dir_all(root);
}
