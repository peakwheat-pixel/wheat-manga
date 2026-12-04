use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::Arc;

use image::{ImageFormat, Rgb, RgbImage};
use lopdf::{dictionary, Document, Stream};
use rusqlite::Connection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::ai::translate::{translate_page_bubbles, LlmEndpointConfig, TranslateBubbleInput};
use crate::db::backup::{create_backup, restore_backup};
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::{CreateRegionInput, UpdateRegionInput};
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_workbench::{create_region, update_region};
use crate::db::DbManager;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::{import_archive, import_folder, import_pdf};
use crate::media::reader::read_page_raw;

pub(crate) fn tmp_fa(name: &str) -> (PathBuf, AppPaths, Arc<DbManager>) {
    let root = std::env::temp_dir().join(format!("nmv2-fa-{name}-{}", Uuid::new_v4()));
    let app_dir = root.join("appdata");
    fs::create_dir_all(&app_dir).unwrap();
    let paths = AppPaths::from_root(app_dir, false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    (root, paths, db)
}

pub(crate) fn png_bytes(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    RgbImage::from_pixel(w, h, Rgb(rgb)).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
    out
}

#[test]
fn test_fa_p0_01_cross_book_zip_and_folder_file_protection() {
    let (root, _paths, db) = tmp_fa("p001");
    let dir_a = root.join("book_a");
    fs::create_dir_all(&dir_a).unwrap();
    let img_a = dir_a.join("01.png");
    fs::write(&img_a, png_bytes(20, 20, [10, 20, 30])).unwrap();
    let book_a = import_folder(&db, &dir_a, "ja".into(), "skip".into()).unwrap();

    let zip_b = root.join("book_b.zip");
    {
        let mut zip = ZipWriter::new(File::create(&zip_b).unwrap());
        zip.start_file("01.png", SimpleFileOptions::default()).unwrap();
        zip.write_all(&png_bytes(20, 20, [40, 50, 60])).unwrap();
        zip.finish().unwrap();
    }
    let _book_b = import_archive(&db, &zip_b, "ja".into(), "skip".into()).unwrap();
    let orig_b = fs::read(&zip_b).unwrap();

    let mgr = ExportManager::new();
    let err_zip = mgr.begin_session(&db, BeginExportInput {
        book_id: book_a.id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: zip_b.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap_err();
    assert!(err_zip.to_string().contains("覆盖"));
    assert_eq!(fs::read(&zip_b).unwrap(), orig_b);

    let err_child = mgr.begin_session(&db, BeginExportInput {
        book_id: book_a.id, export_format: "zip".into(), image_format: "png".into(),
        output_path: img_a.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap_err();
    assert!(err_child.to_string().contains("覆盖"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_fa_p1_01_secret_redaction_and_p1_02_restore_table_validation() {
    let (root, paths, db) = tmp_fa("p101");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    rt.spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":{"message":"invalid key SECRET_XYZ_999","code":"invalid_api_key"}}"#;
            let resp = format!("HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    let cfg = LlmEndpointConfig {
        base_url: format!("http://{addr}/v1"), model: "m".into(),
        api_key: Some("SECRET_XYZ_999".into()), vlm_enabled: false, timeout_secs: 15,
    };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let client = reqwest::Client::new();
    let err = rt.block_on(translate_page_bubbles(&client, &cfg, &tpl, &[], &[], &[TranslateBubbleInput { id: "r".into(), index: 0, source_text: "あ".into() }], None)).unwrap_err();
    let msg = err.to_string();
    assert!(!msg.contains("SECRET_XYZ_999") && msg.contains("401"));

    let fake_db = root.join("empty.sqlite");
    Connection::open(&fake_db).unwrap().execute("CREATE TABLE other (id INT);", []).unwrap();
    let bad_zip = paths.backups_dir.join("non_app.zip");
    {
        let mut zip = ZipWriter::new(File::create(&bad_zip).unwrap());
        zip.start_file("library.sqlite", SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(&fake_db).unwrap()).unwrap();
        zip.finish().unwrap();
    }
    assert!(restore_backup(&db, "non_app.zip").unwrap_err().to_string().contains("缺少核心应用表"));

    let (db_a, db_b) = (db.clone(), db.clone());
    let h1 = std::thread::spawn(move || create_backup(&db_a, false, "conc").unwrap());
    let h2 = std::thread::spawn(move || create_backup(&db_b, false, "conc").unwrap());
    assert_ne!(h1.join().unwrap().filename, h2.join().unwrap().filename);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_fa_p1_03_pdf_import_flate_vs_vector_and_p1_04_p1_05_pdf_export() {
    let (root, _paths, db) = tmp_fa("pdf");
    let vec_pdf = root.join("vector.pdf");
    let mut d1 = Document::with_version("1.4");
    let pid1 = d1.new_object_id();
    let cid1 = d1.add_object(Stream::new(dictionary! {}, b"BT /F1 12 Tf (hi) Tj ET".to_vec()));
    let pg1 = d1.add_object(dictionary! { "Type" => "Page", "Parent" => pid1, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()], "Contents" => cid1 });
    let cat1 = d1.add_object(dictionary! { "Type" => "Catalog", "Pages" => pid1 });
    d1.objects.insert(pid1, dictionary! { "Type" => "Pages", "Kids" => vec![pg1.into()], "Count" => 1 }.into());
    d1.trailer.set("Root", cat1);
    d1.save(&vec_pdf).unwrap();
    assert!(import_pdf(&db, &vec_pdf, "ja".into(), "skip".into()).is_err());

    let flate_pdf = root.join("flate.pdf");
    let mut d2 = Document::with_version("1.4");
    let pid2 = d2.new_object_id();
    let mut img_stream = Stream::new(dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => 8, "Height" => 8,
        "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
    }, vec![200_u8; 8 * 8 * 3]);
    let _ = img_stream.compress();
    let iid = d2.add_object(img_stream);
    let res2 = d2.add_object(dictionary! { "XObject" => dictionary! { "Im0" => iid } });
    let cid2 = d2.add_object(Stream::new(dictionary! {}, b"q 8 0 0 8 0 0 cm /Im0 Do Q".to_vec()));
    let pg2 = d2.add_object(dictionary! { "Type" => "Page", "Parent" => pid2, "MediaBox" => vec![0.into(), 0.into(), 8.into(), 8.into()], "Resources" => res2, "Contents" => cid2 });
    let cat2 = d2.add_object(dictionary! { "Type" => "Catalog", "Pages" => pid2 });
    d2.objects.insert(pid2, dictionary! { "Type" => "Pages", "Kids" => vec![pg2.into()], "Count" => 1 }.into());
    d2.trailer.set("Root", cat2);
    d2.save(&flate_pdf).unwrap();

    let book = import_pdf(&db, &flate_pdf, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let raw = read_page_raw(&db, &pages[0].id).unwrap();
    assert_eq!(raw.mime, "image/png");

    let r = create_region(&db, CreateRegionInput {
        page_id: pages[0].id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.5, bbox_h: 0.5,
        in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
        source_text: Some("A".into()), translated_text: Some("原始快照译文".into()),
    }).unwrap();

    let mgr = ExportManager::new();
    let pdf_notext = root.join("notext.pdf");
    let s1 = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id.clone(), export_format: "pdf".into(), image_format: "png".into(),
        output_path: pdf_notext.to_string_lossy().to_string(), upscale_enabled: false, include_text: false,
    }).unwrap();
    mgr.append_page(&db, &s1, 0, pages[0].id.clone(), 8, 8, raw.bytes.clone(), None).unwrap();
    mgr.finalize_session(&db, &s1).unwrap();
    let doc_no = Document::load(&pdf_notext).unwrap();
    assert_eq!(doc_no.version, "1.5");
    assert!(!doc_no.objects.values().any(|o| o.as_stream().ok().and_then(|st| st.decompressed_content().ok()).is_some_and(|b| String::from_utf8_lossy(&b).contains("3 Tr"))));

    let pdf_snap = root.join("snap.pdf");
    let s2 = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id, export_format: "pdf".into(), image_format: "png".into(),
        output_path: pdf_snap.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    mgr.append_page(&db, &s2, 0, pages[0].id.clone(), 8, 8, raw.bytes, None).unwrap();
    update_region(&db, UpdateRegionInput {
        id: r.id, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.5, bbox_h: 0.5,
        in_bubble: true, is_sfx: false, source_text: "A".into(), translated_text: "篡改后新文本".into(),
        font_family: None, font_size: None, writing_mode: "horizontal".into(), text_color: "#000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.2,
        letter_spacing: 0.0, text_align: "center".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: true,
    }).unwrap();
    mgr.finalize_session(&db, &s2).unwrap();
    let doc_yes = Document::load(&pdf_snap).unwrap();
    assert!(doc_yes.objects.values().any(|o| o.as_dict().ok().is_some_and(|d| d.has(b"FontFile2"))));
    let _ = fs::remove_dir_all(root);
}
