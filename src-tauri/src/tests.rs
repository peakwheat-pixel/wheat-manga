use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::ai::registry::scan_models_dir;
use crate::db::backup::{create_backup, restore_backup};
use crate::db::paths::AppPaths;
use crate::db::repo_books::{delete_book, get_book_summary, list_books, list_pages};
use crate::db::repo_settings::list_prompt_templates;
use crate::db::DbManager;
use crate::media::importer::{import_archive, import_folder, import_images};
use crate::media::reader::{pdf_placeholder_svg, read_clean_or_raw};

/// 进程级全局日志目录的测试互斥锁：切换日志目录或断言日志内容的测试都要持有它。
/// NM-089 改成按线程隔离日志文件后，日志断言已不依赖执行顺序，这把锁只剩保险作用（N32，保留不删）
pub(crate) static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

/// 「一读就 panic」的凭据读取替身：用在「这段代码不该读凭据」的断言里，被调用即测试失败
pub(crate) fn refuse_keyring(_: &str) -> crate::error::AppResult<Option<String>> {
    panic!("这段代码不该读取凭据：被调用即说明它绕过了预期路径")
}

/// 「没有存过凭据」的读取替身：代码必须读凭据的路径（如 http 插件发请求）用它，不触碰真实的凭据管理器
pub(crate) fn no_record(_: &str) -> crate::error::AppResult<Option<String>> {
    Ok(None)
}

pub(crate) struct TempDirGuard(pub PathBuf);

impl TempDirGuard {
    pub fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl std::ops::Deref for TempDirGuard {
    type Target = PathBuf;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        remove_dir_with_retry(&self.0);
    }
}

/// 删除测试临时目录。Windows 上文件句柄常常晚一步才释放（SQLite、内存映射、杀毒软件扫描）：
/// 逐次拉长间隔重试，仍删不掉就把路径报出来，不悄悄留下测试残留
pub(crate) fn remove_dir_with_retry(dir: &std::path::Path) {
    let mut delay = std::time::Duration::from_millis(20);
    loop {
        match fs::remove_dir_all(dir) {
            Ok(()) => break,
            Err(_) if delay <= std::time::Duration::from_millis(320) => std::thread::sleep(delay),
            Err(err) => {
                eprintln!("[tests] 临时目录清理失败，残留在 {}: {err}", dir.display());
                break;
            }
        }
        delay *= 2;
    }
}

fn temp_dir(name: &str) -> TempDirGuard {
    TempDirGuard::new(&format!("nmv2-test-{name}"))
}

/// 生成合法的 1x1 像素 PNG 字节流
fn tiny_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

#[test]
fn test_wal_schema_and_builtin_templates() {
    let root = temp_dir("schema");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths).unwrap());

    let mode: String = db
        .read(|c| Ok(c.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");

    let templates = list_prompt_templates(&db).unwrap();
    assert!(templates.len() >= 3);
    assert!(templates.iter().any(|t| t.name == "日漫自然口语" && t.is_builtin));

}

#[test]
fn test_readonly_imports_and_safe_delete() {
    let root = temp_dir("import");
    let src_dir = root.join("src_manga");
    fs::create_dir_all(&src_dir).unwrap();
    let img1 = src_dir.join("001.png");
    let img2 = src_dir.join("002.png");
    fs::write(&img1, tiny_png()).unwrap();
    fs::write(&img2, tiny_png()).unwrap();

    let zip_path = root.join("chapter.zip");
    {
        let mut zip = ZipWriter::new(File::create(&zip_path).unwrap());
        zip.start_file("01.png", SimpleFileOptions::default()).unwrap();
        zip.write_all(&tiny_png()).unwrap();
        zip.finish().unwrap();
    }

    let paths = AppPaths::from_root(root.join("appdata"), false).unwrap();
    let db = DbManager::open(paths).unwrap();

    let folder_book = import_folder(&db, &src_dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(folder_book.page_count, 2);

    let zip_book = import_archive(&db, &zip_path, "auto".into(), "skip".into()).unwrap();
    assert_eq!(zip_book.source_type, "zip");
    assert_eq!(zip_book.page_count, 1);

    let imgs_book = import_images(&db, &[img1.clone()], "ko".into(), "translate".into()).unwrap();
    assert!(imgs_book.source_path.starts_with("images://"));

    // 删书不删原图
    delete_book(&db, folder_book.id).unwrap();
    assert!(img1.is_file() && img2.is_file());
    assert_eq!(list_books(&db).unwrap().len(), 2);

}

#[test]
fn test_backup_restore_and_corrupt_rejection() {
    let root = temp_dir("backup");
    let src_dir = root.join("manga");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("p1.png"), tiny_png()).unwrap();

    let paths = AppPaths::from_root(root.join("appdata"), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();

    let book = import_folder(&db, &src_dir, "auto".into(), "skip".into()).unwrap();
    let snap = create_backup(&db, false, "backup").unwrap();

    // 删除书籍后恢复备份，书籍应重新出现
    delete_book(&db, book.id.clone()).unwrap();
    assert!(list_books(&db).unwrap().is_empty());

    restore_backup(&db, &snap.filename).unwrap();
    assert_eq!(list_books(&db).unwrap().len(), 1);

    // 构造损坏备份包应被 integrity_check 拦截
    let bad_zip = paths.backups_dir.join("bad.zip");
    {
        let mut zip = ZipWriter::new(File::create(&bad_zip).unwrap());
        zip.start_file("library.sqlite", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"not a sqlite file").unwrap();
        zip.finish().unwrap();
    }
    assert!(restore_backup(&db, "bad.zip").is_err());

}

#[test]
fn test_models_scan_and_clean_cache_fallback() {
    let root = temp_dir("models");
    let paths = AppPaths::from_root(root.join("appdata"), false).unwrap();

    let det_dir = paths.models_dir.join("detector").join("rfdetr-test");
    fs::create_dir_all(&det_dir).unwrap();
    fs::write(det_dir.join("weights.onnx"), b"dummy").unwrap();
    fs::write(
        det_dir.join("model.json"),
        r#"{"id":"rfdetr-test","name":"RF-DETR Test","task":"detector","backend":"ort","arch":"rfdetr_seg","files":[{"role":"weights","path":"weights.onnx"}]}"#,
    )
    .unwrap();

    let bad_dir = paths.models_dir.join("ocr").join("bad-backend");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(
        bad_dir.join("model.json"),
        r#"{"id":"bad","name":"Bad","task":"ocr","backend":"pytorch_raw","arch":"x","files":[]}"#,
    )
    .unwrap();

    let scanned = scan_models_dir(&paths.models_dir).unwrap();
    assert_eq!(scanned.len(), 2);
    assert!(scanned.iter().any(|m| m.id == "rfdetr-test" && m.weights_ready));
    assert!(scanned.iter().any(|m| m.id == "bad" && !m.weights_ready));

    // 验证 clean 缓存缺失时优雅回退原图
    let src_dir = root.join("manga");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("01.png"), tiny_png()).unwrap();
    let db = DbManager::open(paths).unwrap();
    let book = import_folder(&db, &src_dir, "auto".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let page_id = pages[0].id.clone();

    db.write(move |conn| {
        conn.execute(
            "UPDATE pages SET clean_image_path = 'cache/clean/missing/01.png' WHERE id = ?1",
            rusqlite::params![page_id],
        )?;
        Ok(())
    })
    .unwrap();

    let payload = read_clean_or_raw(&db, &pages[0].id).unwrap();
    assert_eq!(payload.bytes, tiny_png());

}

#[test]
fn test_clean_image_path_security() {
    let root = temp_dir("pathsec");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();

    assert!(paths.resolve_clean_image("cache/clean/b1/p1.png").is_some());
    assert!(paths.resolve_clean_image("library.sqlite").is_none());
    assert!(paths.resolve_clean_image("cache/clean/../../etc/passwd").is_none());
    assert!(paths.resolve_clean_image("C:foo.png").is_none());
    assert!(paths.resolve_clean_image("/abs/path.png").is_none());

}

#[test]
fn test_model_sha256_and_manifest_fields() {
    let root = temp_dir("sha256");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let det_dir = paths.models_dir.join("detector").join("m1");
    fs::create_dir_all(&det_dir).unwrap();
    fs::write(det_dir.join("w.onnx"), b"abc").unwrap();
    // sha256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
    fs::write(
        det_dir.join("model.json"),
        r#"{"id":"m1","name":"M1","task":"detector","backend":"ort","arch":"rfdetr","files":[{"role":"weights","path":"w.onnx","sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}],"input":{"size":1152},"defaults":{"conf":0.35}}"#,
    )
    .unwrap();

    let ok_scan = scan_models_dir(&paths.models_dir).unwrap();
    assert_eq!(ok_scan.len(), 1);
    assert!(ok_scan[0].weights_ready);
    assert_eq!(ok_scan[0].sha256_verified, Some(true));
    assert!(ok_scan[0].input.is_some());
    assert!(ok_scan[0].defaults.is_some());

    fs::write(det_dir.join("w.onnx"), b"tampered").unwrap();
    let bad_scan = scan_models_dir(&paths.models_dir).unwrap();
    assert!(!bad_scan[0].weights_ready);
    assert_eq!(bad_scan[0].sha256_verified, Some(false));

}

#[test]
fn test_backup_uniqueness_single_query_and_pdf_fallback() {
    let root = temp_dir("bkuniq");
    let src_dir = root.join("manga");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("01.png"), tiny_png()).unwrap();

    let paths = AppPaths::from_root(root.join("appdata"), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let book = import_folder(&db, &src_dir, "auto".into(), "skip".into()).unwrap();

    assert!(get_book_summary(&db, &book.id).unwrap().is_some());
    assert!(get_book_summary(&db, "missing-id").unwrap().is_none());

    let b1 = create_backup(&db, false, "backup").unwrap();
    let b2 = create_backup(&db, false, "backup").unwrap();
    assert_ne!(b1.filename, b2.filename);

    let svg = pdf_placeholder_svg(3);
    assert_eq!(svg.mime, "image/svg+xml");
    assert!(String::from_utf8_lossy(&svg.bytes).contains("PDF 第 3 页"));

}
