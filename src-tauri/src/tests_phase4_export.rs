use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::Arc;

use image::{ImageFormat, RgbImage};
use lopdf::Document;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;
use zip::ZipArchive;

use crate::ai::http_plugin::{HttpInpaintPlugin, HttpUpscalePlugin};
use crate::ai::registry::scan_models_dir;
use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer, UpscaleEngine};
use crate::db::models::ReadingStateItem;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_reading::{get_reading_state, save_reading_state};
use crate::db::repo_workbench::create_region;
use crate::db::DbManager;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;

fn tmp_p4(name: &str) -> (PathBuf, AppPaths, Arc<DbManager>, String, Vec<crate::db::models::PageItem>) {
    let root = std::env::temp_dir().join(format!("nmv2-p4-{name}-{}", Uuid::new_v4()));
    let app_dir = root.join("appdata");
    fs::create_dir_all(&app_dir).unwrap();
    let paths = AppPaths::from_root(app_dir, false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(100, 140, image::Rgb([230, 235, 240])).save(src.join("01.png")).unwrap();
    RgbImage::from_pixel(100, 140, image::Rgb([220, 225, 230])).save(src.join("02.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    (root, paths, db, book.id, pages)
}

fn sample_png_bytes(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
    out
}

#[test]
fn test_phase4_zip_export_and_cancel_cleanup() {
    let (root, _paths, db, book_id, pages) = tmp_p4("zip");
    let mgr = ExportManager::new();
    let zip_path = root.join("out.zip");

    // 禁止覆盖数据目录或数据库/缓存子路径
    let err_db = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: db.paths().db_file.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap_err();
    assert!(err_db.to_string().contains("应用数据目录"));

    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: zip_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    let b1 = sample_png_bytes(60, 80, [10, 20, 30]);
    let b2 = sample_png_bytes(60, 80, [40, 50, 60]);
    mgr.append_page(&db, &sid, 1, pages[1].id.clone(), 60, 80, b2.clone(), None).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 60, 80, b1.clone(), None).unwrap();

    let res = mgr.finalize_session(&db, &sid).unwrap();
    assert_eq!(res.page_count, 2);
    assert!(zip_path.is_file());
    let session_tmp = db.paths().root.join("export-staging").join(format!("nmv2-export-{sid}"));
    assert!(!session_tmp.exists());

    let mut archive = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
    assert_eq!(archive.len(), 2);
    let mut e1 = Vec::new();
    archive.by_name("0001.png").unwrap().read_to_end(&mut e1).unwrap();
    assert_eq!(e1, b1);

    let sid_cancel = mgr.begin_session(&db, BeginExportInput {
        book_id, export_format: "zip".into(), image_format: "png".into(),
        output_path: root.join("cancel.zip").to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    let cancel_tmp = db.paths().root.join("export-staging").join(format!("nmv2-export-{sid_cancel}"));
    assert!(cancel_tmp.is_dir());
    mgr.cancel_session(&sid_cancel);
    assert!(!cancel_tmp.exists());
    assert!(mgr.finalize_session(&db, &sid_cancel).is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase4_searchable_pdf_with_cjk_tounicode() {
    let (root, _paths, db, book_id, pages) = tmp_p4("pdf");
    create_region(&db, CreateRegionInput {
        page_id: pages[0].id.clone(), bbox_x: 0.1, bbox_y: 0.2, bbox_w: 0.4, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("テスト".into()), translated_text: Some("你好\n世界".into()),
    }).unwrap();

    let mgr = ExportManager::new();
    let pdf_path = root.join("book.pdf");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id, export_format: "pdf".into(), image_format: "png".into(),
        output_path: pdf_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 100, 140, sample_png_bytes(100, 140, [200, 210, 220]), None).unwrap();
    mgr.append_page(&db, &sid, 1, pages[1].id.clone(), 100, 140, sample_png_bytes(100, 140, [180, 190, 200]), None).unwrap();

    let res = mgr.finalize_session(&db, &sid).unwrap();
    assert_eq!(res.page_count, 2);
    let doc = Document::load(&pdf_path).unwrap();
    assert_eq!(doc.get_pages().len(), 2);

    let mut found_tounicode = false;
    let mut found_invisible_tr = false;
    let mut found_dct_image = false;
    for obj in doc.objects.values() {
        if let Ok(stream) = obj.as_stream() {
            if stream.dict.get(b"Filter").ok().and_then(|o| o.as_name().ok()) == Some(b"DCTDecode") {
                found_dct_image = true;
            }
            if let Ok(bytes) = stream.decompressed_content().or_else(|_| Ok::<_, lopdf::Error>(stream.content.clone())) {
                let s = String::from_utf8_lossy(&bytes);
                if s.contains("beginbfchar") && s.contains("4F60") {
                    found_tounicode = true;
                }
                if s.contains("3 Tr") {
                    found_invisible_tr = true;
                }
            }
        }
    }
    assert!(found_tounicode);
    assert!(found_invisible_tr);
    assert!(found_dct_image);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase4_http_plugin_manifest_and_mock_e2e() {
    let root = std::env::temp_dir().join(format!("nmv2-p4-http-{}", Uuid::new_v4()));
    let models_dir = root.join("models");
    let up_dir = models_dir.join("upscale").join("http-up");
    let inp_dir = models_dir.join("inpaint").join("http-gen");
    fs::create_dir_all(&up_dir).unwrap();
    fs::create_dir_all(&inp_dir).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let ret_up = sample_png_bytes(8, 8, [12, 34, 56]);
    let ret_inp = sample_png_bytes(4, 4, [78, 90, 12]);
    let ret_up_c = ret_up.clone();
    let ret_inp_c = ret_inp.clone();
    rt.spawn(async move {
        for i in 0..2 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let payload = if i == 0 { &ret_up_c } else { &ret_inp_c };
                let hdr = format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(payload).await;
            }
        }
    });

    let ep = format!("http://{addr}/infer");
    fs::write(up_dir.join("model.json"), serde_json::json!({
        "id": "http-up", "name": "HTTP Upscaler", "task": "upscale", "backend": "http_plugin",
        "arch": "http_upscale", "defaults": { "endpoint": ep }
    }).to_string()).unwrap();
    fs::write(inp_dir.join("model.json"), serde_json::json!({
        "id": "http-gen", "name": "HTTP Inpainter", "task": "inpaint", "backend": "http_plugin",
        "arch": "http_generative", "defaults": { "endpoint": ep }
    }).to_string()).unwrap();

    let scanned = scan_models_dir(&models_dir).unwrap();
    assert_eq!(scanned.len(), 2);
    assert!(scanned.iter().all(|m| m.weights_ready));

    let up_plugin = HttpUpscalePlugin::from_plugin(scanned.iter().find(|m| m.id == "http-up").unwrap()).unwrap();
    let inp_plugin = HttpInpaintPlugin::from_plugin(scanned.iter().find(|m| m.id == "http-gen").unwrap()).unwrap();
    let src_img = ImageBuffer { width: 4, height: 4, rgb: vec![0; 4 * 4 * 3] };
    let up_res = up_plugin.upscale(&src_img, 2).unwrap();
    assert_eq!((up_res.width, up_res.height, &up_res.rgb[0..3]), (8, 8, &[12_u8, 34, 56][..]));
    let inp_res = inp_plugin.inpaint(&src_img, &MaskBuffer { width: 4, height: 4, data: vec![255; 16] }).unwrap();
    assert_eq!((inp_res.width, inp_res.height, &inp_res.rgb[0..3]), (4, 4, &[78_u8, 90, 12][..]));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase4_reading_state_scroll_double_and_bookmarks() {
    let (root, _paths, db, book_id, _pages) = tmp_p4("read");
    let state = ReadingStateItem {
        book_id: book_id.clone(),
        current_page_index: 1,
        scroll_offset_y: 428.5,
        read_direction: "webtoon".into(),
        layout_mode: "double".into(),
        bookmarks_json: "[0,1]".into(),
        updated_at: String::new(),
    };
    save_reading_state(&db, state).unwrap();
    let loaded = get_reading_state(&db, &book_id).unwrap();
    assert_eq!(loaded.current_page_index, 1);
    assert!((loaded.scroll_offset_y - 428.5).abs() < 1e-6);
    assert_eq!(loaded.read_direction, "webtoon");
    assert_eq!(loaded.layout_mode, "double");
    assert_eq!(loaded.bookmarks_json, "[0,1]");
    let _ = fs::remove_dir_all(root);
}
