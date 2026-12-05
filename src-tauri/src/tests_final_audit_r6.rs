use std::fs::{self, File};
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::ai::translate::{translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput};
use crate::db::backup::{create_backup, restore_backup};
use crate::db::models::PromptTemplateItem;
use crate::db::repo_books::{list_books, list_pages};
use crate::error::AppResult;
use crate::export::archive::stage_export_output;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::{import_archive, import_folder};
use crate::security::credentials::safe_http_error_summary;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn write_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let mut z = ZipWriter::new(File::create(path).unwrap());
    for (name, data) in entries {
        z.start_file(*name, SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

fn begin_zip_export(mgr: &ExportManager, db: &Arc<crate::db::DbManager>, book_id: &str, out: &std::path::Path) -> String {
    mgr.begin_session(db, BeginExportInput {
        book_id: book_id.into(), export_format: "zip".into(), image_format: "png".into(),
        output_path: out.to_string_lossy().to_string(), upscale_enabled: false, include_text: false,
    }).unwrap()
}

/// 整库恢复必须与导入落库、导出提交共用同一把提交边界锁：持锁期间恢复不得开始切换
#[test]
fn test_r6_p0_01_restore_waits_for_source_commit_lock() {
    let (root, _paths, db) = tmp_fa("r6-lock");
    let snap = create_backup(&db, false, "lock").unwrap();
    let guard = db.lock_source_commit();
    let (tx, rx) = std::sync::mpsc::channel::<AppResult<crate::db::models::RestoreBackupResult>>();
    let (db2, name) = (db.clone(), snap.filename.clone());
    let worker = std::thread::spawn(move || {
        let _ = tx.send(restore_backup(&db2, &name));
    });
    assert!(rx.recv_timeout(Duration::from_millis(800)).is_err(), "持锁期间恢复不应完成");
    drop(guard);
    assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap().unwrap().db_restored);
    worker.join().unwrap();
    let _ = fs::remove_dir_all(root);
}

/// 读不到导出目标的物理身份时必须拒绝，而不是退回路径字符串比较——那样硬链接别名就能绕过原件保护
#[test]
#[cfg(windows)]
fn test_r6_p0_01_unreadable_file_identity_blocks_export() {
    use std::os::windows::fs::OpenOptionsExt;

    let (root, _paths, db) = tmp_fa("r6-ident");
    let zip_orig = root.join("orig.zip");
    write_zip(&zip_orig, &[("01.png", &png_bytes(16, 16, [11, 22, 33]))]);
    let orig_bytes = fs::read(&zip_orig).unwrap();
    let book = import_archive(&db, &zip_orig, "ja".into(), "skip".into()).unwrap();
    let alias_path = root.join("alias_link.zip");
    fs::hard_link(&zip_orig, &alias_path).unwrap();
    // 以独占方式持有原件：任何读取句柄都打不开，文件身份无从获取
    let holder = fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&zip_orig).unwrap();

    let err = ExportManager::new()
        .begin_session(&db, BeginExportInput {
            book_id: book.id, export_format: "zip".into(), image_format: "png".into(),
            output_path: alias_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: false,
        })
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("物理身份"), "{msg}");
    drop(holder);
    assert_eq!(fs::read(&alias_path).unwrap(), orig_bytes, "原件不得被改动");
    let _ = fs::remove_dir_all(root);
}

/// 带触发器的备份应在切换前被拒绝，旧库与旧缓存都必须原样保留
#[test]
fn test_r6_p1_02_failed_restore_keeps_old_db_and_old_cache() {
    let (root, paths, db) = tmp_fa("r6-restore");
    let dir = root.join("manga");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("01.png"), png_bytes(8, 8, [1, 2, 3])).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(list_pages(&db, &book.id).unwrap().len(), 1);
    fs::create_dir_all(&paths.clean_cache_dir).unwrap();
    fs::write(paths.clean_cache_dir.join("old-generation.png"), b"old-cache").unwrap();

    // 备份包：当前库 + 一份新缓存，但内置模板的种子插入会失败，应在执行前拒绝
    let base = create_backup(&db, false, "base").unwrap();
    let mut src = zip::ZipArchive::new(File::open(paths.backups_dir.join(&base.filename)).unwrap()).unwrap();
    let mut sql_buf = Vec::new();
    std::io::Read::read_to_end(&mut src.by_name("library.sqlite").unwrap(), &mut sql_buf).unwrap();
    drop(src);
    let poisoned_db = root.join("poisoned.sqlite");
    fs::write(&poisoned_db, &sql_buf).unwrap();
    let conn = Connection::open(&poisoned_db).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER audit_block_seed BEFORE INSERT ON prompt_templates
         BEGIN SELECT RAISE(ABORT, 'audit seed failure'); END;",
    ).unwrap();
    drop(conn);
    let poisoned = paths.backups_dir.join("poisoned.zip");
    write_zip(&poisoned, &[
        ("library.sqlite", &fs::read(&poisoned_db).unwrap()),
        ("manifest.json", br#"{"schema_version":1,"includes_clean_cache":true}"#),
        ("cache/clean/new-generation.png", b"new-cache"),
    ]);

    let err = restore_backup(&db, "poisoned.zip").unwrap_err();
    assert!(err.to_string().contains("触发器"), "{err}");
    assert_eq!(list_books(&db).unwrap()[0].id, book.id, "旧库应继续服役");
    assert_eq!(list_pages(&db, &book.id).unwrap().len(), 1);
    assert!(paths.clean_cache_dir.join("old-generation.png").is_file(), "旧缓存应保留");
    assert!(!paths.clean_cache_dir.join("new-generation.png").exists(), "新缓存不得混入旧库");

    let names = |d: &std::path::Path| -> Vec<String> {
        fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()
    };
    for n in names(&paths.root) {
        assert!(!n.starts_with(".clean-old-") && !n.starts_with(".clean-next-") && !n.ends_with(".rollback"), "{n}");
    }
    assert!(!names(&paths.backups_dir).iter().any(|n| n.starts_with(".restore-stage-")));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r6_p1_01_remote_error_code_allowlist() {
    let secret = "sk-r6-SECRET-KEY-VALUE";
    let leak = safe_http_error_summary(
        "翻译请求失败", reqwest::StatusCode::UNAUTHORIZED,
        &format!(r#"{{"error":{{"message":"漫画原文 第一话 key {secret}","code":"SYNTHETIC_MANGA_LINE_42"}}}}"#),
        &[secret],
    );
    assert!(!leak.contains("SYNTHETIC_MANGA_LINE_42") && !leak.contains(secret), "{leak}");
    assert!(leak.contains("401"));
    let known = safe_http_error_summary(
        "翻译请求失败", reqwest::StatusCode::UNAUTHORIZED,
        &format!(r#"{{"error":{{"code":"invalid_api_key","message":"bad key {secret}"}}}}"#),
        &[secret],
    );
    assert!(known.contains("invalid_api_key") && !known.contains(secret), "{known}");
    // 远端把错误码字段直接填成密钥：即使命中白名单也不回显
    let as_code = safe_http_error_summary("x", reqwest::StatusCode::BAD_REQUEST, r#"{"error":{"code":"invalid_api_key"}}"#, &["invalid_api_key"]);
    assert!(!as_code.contains("invalid_api_key"), "{as_code}");

    // 经完整翻译链路：非 2xx 的自定义错误码不得携带漫画原文进入页面错误信息
    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        if let Ok((mut sock, _)) = lis.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":{"message":"漫画原文 SYNTHETIC_MANGA_LINE_42","code":"SYNTHETIC_MANGA_LINE_42"}}"#;
            let resp = format!("HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    let cfg = LlmEndpointConfig {
        base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: Some(secret.into()), vlm_enabled: false, timeout_secs: 15,
    };
    let tpl = PromptTemplateItem {
        id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(),
        is_builtin: true, updated_at: String::new(),
    };
    let err = rt.block_on(translate_page_bubbles(
        &reqwest::Client::new(), &cfg, &tpl, &[], &[],
        &[TranslateBubbleInput { id: "r".into(), index: 0, source_text: "あ".into() }], None,
    )).unwrap_err();
    let msg = err.to_string();
    assert!(!msg.contains("SYNTHETIC_MANGA_LINE_42") && !msg.contains(secret), "{msg}");
}

/// 封装期间取消必须在提交点被看到：暂存成品丢弃、目标路径不出现文件；已提交的会话则不受取消影响
#[test]
fn test_r6_p2_01_cancel_during_finalize_discards_staged_output() {
    let (root, _paths, db) = tmp_fa("r6-p201");
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("01.png"), png_bytes(16, 16, [7, 8, 9])).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().remove(0);
    let img = png_bytes(16, 16, [7, 8, 9]);
    let mgr = ExportManager::new();

    let cancelled_out = root.join("cancelled.zip");
    let sid = begin_zip_export(&mgr, &db, &book.id, &cancelled_out);
    mgr.append_page(&db, &sid, 0, page.id.clone(), 16, 16, img.clone(), None).unwrap();
    let entry = mgr.get_session_entry(&sid).unwrap();
    let job = mgr.begin_finalize(&entry).unwrap();
    assert!(mgr.finalize_session(&db, &sid).is_err(), "重复封装应拒绝且保留原会话");
    assert_eq!(job.pages.len(), 1);
    assert!(mgr.get_session_entry(&sid).is_ok(), "封装期间会话必须仍在表中，取消才能找到它");
    mgr.cancel_session(&sid);
    assert!(mgr.get_session_entry(&sid).is_err());
    let staged = stage_export_output(&job).unwrap();
    let staged_tmp = staged.tmp_path().to_path_buf();
    assert!(staged_tmp.is_file(), "暂存成品已写出");
    let err = mgr.commit_staged(&db, &entry, staged).unwrap_err();
    assert!(err.to_string().contains("已取消"), "{err}");
    assert!(!staged_tmp.exists(), "取消后暂存成品应清理");
    assert!(!cancelled_out.exists(), "取消后不得写出目标文件");

    let kept_out = root.join("kept.zip");
    let sid2 = begin_zip_export(&mgr, &db, &book.id, &kept_out);
    mgr.append_page(&db, &sid2, 0, page.id.clone(), 16, 16, img, None).unwrap();
    let entry2 = mgr.get_session_entry(&sid2).unwrap();
    let job2 = mgr.begin_finalize(&entry2).unwrap();
    let staged2 = stage_export_output(&job2).unwrap();
    let res = mgr.commit_staged(&db, &entry2, staged2).unwrap();
    assert_eq!(res.page_count, 1);
    mgr.cancel_session(&sid2);
    assert!(kept_out.is_file(), "已提交的导出不受事后取消影响");
    let _ = fs::remove_dir_all(root);
}
