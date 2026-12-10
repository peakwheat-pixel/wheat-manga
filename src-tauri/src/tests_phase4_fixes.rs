use std::fs::{self, File};
use std::io::Cursor;
use std::sync::Arc;

use image::{ImageFormat, RgbImage, Rgba, RgbaImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::ZipArchive;

use crate::ai::http_plugin::HttpInpaintPlugin;
use crate::ai::registry::scan_models_dir_with;
use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer, UpscaleEngine};
use crate::ai::upscale_ort::{feather_weight_1d, tile_ranges, upscale_tiled_with};
use crate::db::models_workbench::UpdateRegionInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::update_region;
use crate::db::DbManager;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;

fn tmp_fix(name: &str) -> (crate::tests::TempDirGuard, AppPaths, Arc<DbManager>, String, Vec<crate::db::models::PageItem>) {
    let root = crate::tests::TempDirGuard::new(&format!("nmv2-p4fix-{name}"));
    let app_dir = root.join("appdata");
    fs::create_dir_all(&app_dir).unwrap();
    let paths = AppPaths::from_root(app_dir, false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(100, 140, image::Rgb([220, 225, 230])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    (root, paths, db, book.id, pages)
}

#[test]
fn test_upscale_feather_no_underflow_and_adaptive_x4_tiling() {
    let ranges = tile_ranges(1000, 512, 32);
    assert_eq!(ranges, vec![(0, 512), (480, 992), (488, 1000)]);

    // P1-01: debug 下全区间不 panic，边缘向中央单调递增至 1.0
    let mut prev = 0.0_f32;
    for pos in 0..512_u32 {
        let w = feather_weight_1d(pos, 1024, 64.0);
        assert!(w >= prev && w <= 1.0);
        assert!((w - feather_weight_1d(1023 - pos, 1024, 64.0)).abs() < 1e-6);
        prev = w;
    }
    assert!((feather_weight_1d(512, 1024, 64.0) - 1.0).abs() < 1e-6);

    // P1-02: x4 模型在 requested=0 自适应下输出完整 4000x4000
    let input = ImageBuffer { width: 1000, height: 1000, rgb: vec![120; 1000 * 1000 * 3] };
    let out = upscale_tiled_with(&input, 0, 512, 32, |tile| {
        let (ow, oh) = (tile.width * 4, tile.height * 4);
        Ok((ow, oh, vec![120.0; (ow as usize) * (oh as usize) * 3]))
    })
    .unwrap();
    assert_eq!((out.width, out.height), (4000, 4000));
    assert_eq!(&out.rgb[0..3], &[120, 120, 120]);
    assert_eq!(&out.rgb[out.rgb.len() - 3..], &[120, 120, 120]);

    // 显式请求 x2 但实际 x4 必须报错而非静默裁切
    let err = upscale_tiled_with(&input, 2, 512, 32, |tile| {
        let (ow, oh) = (tile.width * 4, tile.height * 4);
        Ok((ow, oh, vec![120.0; (ow as usize) * (oh as usize) * 3]))
    })
    .unwrap_err();
    assert!(err.to_string().contains("不一致"));
}

#[test]
fn test_p1_05_bbox_or_style_edit_sets_manual_edited_and_survives_rerun() {
    let (_root, _paths, db, _book_id, pages) = tmp_fix("p105");
    let pid = pages[0].id.clone();
    let inserted = replace_unlocked_regions(&db, pid.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: Some(0), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let r = &inserted[0];
    assert!(!r.manual_edited);

    // 即使调用方传 manual_edited: false，只要挪动框或改样式，后端也必须自动置 manual_edited = true
    let moved = update_region(&db, UpdateRegionInput {
        id: r.id.clone(), bbox_x: 0.35, bbox_y: r.bbox_y, bbox_w: r.bbox_w, bbox_h: r.bbox_h,
        in_bubble: r.in_bubble, is_sfx: r.is_sfx, source_text: r.source_text.clone(),
        translated_text: r.translated_text.clone(), font_family: r.font_family.clone(),
        font_size: Some(26.0), writing_mode: r.writing_mode.clone(), text_color: "#ff0000".into(),
        stroke_color: r.stroke_color.clone(), bg_color: r.bg_color.clone(), stroke_width: r.stroke_width,
        rotation: r.rotation, line_height: r.line_height, letter_spacing: r.letter_spacing,
        text_align: r.text_align.clone(), inpaint_mode: r.inpaint_mode.clone(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false,
    }).unwrap();
    assert!(moved.manual_edited);

    let after = replace_unlocked_regions(&db, pid, vec![DetectedRegionInsert {
        sort_order: 0, panel_index: Some(0), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let kept = after.iter().find(|item| item.id == r.id).expect("精修后的检测框不应被重跑删除");
    assert!((kept.bbox_x - 0.35).abs() < 1e-6);
    assert_eq!(kept.text_color, "#ff0000");
}

#[test]
fn test_export_dedup_drop_cleanup_path_guard_and_alpha_pdf() {
    let (root, paths, db, book_id, pages) = tmp_fix("exp");
    let (_r2, _p2, db2, _b2, pages2) = tmp_fix("other");

    let mgr = ExportManager::new();
    // Drop 自动清理临时目录 + 保护 cache/clean 子路径
    assert!(mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: paths.clean_cache_dir.join("evil.zip").to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).is_err());

    let drop_sid;
    {
        let temp_mgr = ExportManager::new();
        drop_sid = temp_mgr.begin_session(&db, BeginExportInput {
            book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
            output_path: root.join("drop.zip").to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
        }).unwrap();
        assert!(db.paths().root.join("export-staging").join(format!("nmv2-export-{drop_sid}")).is_dir());
    }
    assert!(!db.paths().root.join("export-staging").join(format!("nmv2-export-{drop_sid}")).exists());

    // 跨书 page_id 拒绝 + 同 page_index 去重 + 含 Alpha PNG 导 PDF 合成白底
    let zip_path = root.join("dedup.zip");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: zip_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    let wrong_page_err = mgr.append_page(&db, &sid, 0, pages2[0].id.clone(), 10, 10, vec![1, 2, 3], None).unwrap_err();
    assert!(wrong_page_err.to_string().contains("不属于当前导出书籍"));

    let mut rgba = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 0]));
    let mut png_alpha = Vec::new();
    rgba.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    rgba.write_to(&mut Cursor::new(&mut png_alpha), ImageFormat::Png).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 16, 16, png_alpha.clone(), None).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 16, 16, png_alpha.clone(), None).unwrap();
    let res = mgr.finalize_session(&db, &sid).unwrap();
    assert_eq!(res.page_count, 1);
    assert_eq!(ZipArchive::new(File::open(&zip_path).unwrap()).unwrap().len(), 1);

    let pdf_path = root.join("alpha.pdf");
    let psid = mgr.begin_session(&db, BeginExportInput {
        book_id, export_format: "pdf".into(), image_format: "png".into(),
        output_path: pdf_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    mgr.append_page(&db, &psid, 0, pages[0].id.clone(), 16, 16, png_alpha, None).unwrap();
    mgr.finalize_session(&db, &psid).unwrap();
    assert!(pdf_path.is_file());
    drop(db2);
}

#[test]
fn test_http_inpaint_mismatch_error_and_registry_guards() {
    let root = crate::tests::TempDirGuard::new("nmv2-p4fix-http");
    let models_dir = root.join("models");
    let bad_id_dir = models_dir.join("inpaint").join("bad");
    let bad_combo_dir = models_dir.join("detector").join("det-http");
    let ok_dir = models_dir.join("inpaint").join("http-gen");
    fs::create_dir_all(&bad_id_dir).unwrap();
    fs::create_dir_all(&bad_combo_dir).unwrap();
    fs::create_dir_all(&ok_dir).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut wrong_png = Vec::new();
    RgbImage::from_pixel(8, 8, image::Rgb([1, 2, 3]))
        .write_to(&mut Cursor::new(&mut wrong_png), ImageFormat::Png)
        .unwrap();
    let wrong_c = wrong_png.clone();
    // 第 3 个请求是超分：记下请求头里的倍率，返回按 defaults.scale 放大的图
    let mut big_png = Vec::new();
    RgbImage::from_pixel(16, 16, image::Rgb([1, 2, 3]))
        .write_to(&mut Cursor::new(&mut big_png), ImageFormat::Png)
        .unwrap();
    let scale_seen = Arc::new(std::sync::Mutex::new(String::new()));
    let scale_seen_in = scale_seen.clone();
    rt.spawn(async move {
        for i in 0..3 {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if i == 0 {
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", wrong_c.len());
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&wrong_c).await;
                } else if i == 1 {
                    let _ = sock.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nboom").await;
                } else {
                    let head = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                    *scale_seen_in.lock().unwrap_or_else(|e| e.into_inner()) = head.lines()
                        .find_map(|line| line.strip_prefix("x-nm-scale:"))
                        .map(|value| value.trim().to_string())
                        .unwrap_or_default();
                    let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", big_png.len());
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&big_png).await;
                }
            }
        }
    });

    let ep = format!("http://{addr}/infer");
    fs::write(bad_id_dir.join("model.json"), serde_json::json!({
        "id": "bad:id", "name": "Bad", "task": "inpaint", "backend": "http_plugin",
        "arch": "http", "defaults": { "endpoint": ep }
    }).to_string()).unwrap();
    fs::write(bad_combo_dir.join("model.json"), serde_json::json!({
        "id": "det-http", "name": "BadCombo", "task": "detector", "backend": "http_plugin",
        "arch": "http", "defaults": { "endpoint": ep }
    }).to_string()).unwrap();
    fs::write(ok_dir.join("model.json"), serde_json::json!({
        "id": "http-gen", "name": "OK", "task": "inpaint", "backend": "http_plugin",
        "arch": "http", "defaults": { "endpoint": ep }
    }).to_string()).unwrap();

    // 目录里有 http_plugin 插件：凭据探测注入「没有存过凭据」，不读真实的凭据管理器
    let scanned = scan_models_dir_with(&models_dir, Some(&|_, _, _| false)).unwrap();
    assert!(!scanned.iter().find(|m| m.id == "bad").unwrap().weights_ready);
    assert!(!scanned.iter().find(|m| m.id == "det-http").unwrap().weights_ready);
    let ok = scanned.iter().find(|m| m.id == "http-gen").unwrap();
    assert_eq!(ok.has_secret, Some(false));

    // 发请求时的凭据读取用注入的：注入「没有存过凭据」，不读真实的凭据管理器
    let plugin = HttpInpaintPlugin::from_plugin_with(ok, crate::tests::no_record).unwrap();
    let img = ImageBuffer { width: 4, height: 4, rgb: vec![0; 48] };
    let mask = MaskBuffer { width: 4, height: 4, data: vec![255; 16] };
    assert!(plugin.inpaint(&img, &mask).unwrap_err().to_string().contains("尺寸"));
    assert!(plugin.inpaint(&img, &mask).unwrap_err().to_string().contains("500"));

    // P1-02: HttpUpscalePlugin 导出路径使用 default_scale 而不硬编码 2：
    // 调用方不指定倍率时，请求头带的是 defaults.scale，输出也是这个倍数
    let up = crate::ai::http_plugin::HttpUpscalePlugin::from_plugin_with(&crate::ai::registry::ModelPluginInfo {
        id: "up".into(), name: "up".into(), task: "upscale".into(), backend: "http_plugin".into(),
        arch: "http".into(), languages: vec![], dir_path: ok_dir.to_string_lossy().into(),
        weights_ready: true, sha256_verified: None, total_bytes: 0, files: vec![],
        input: None, defaults: Some(serde_json::json!({"endpoint": ep, "scale": 4})), has_secret: Some(false), error: None,
    }, crate::tests::no_record).unwrap();
    let out = up.upscale(&img, 0).unwrap();
    assert_eq!((out.width, out.height), (16, 16), "输出应是输入的 defaults.scale（4）倍，而不是写死的 2 倍");
    assert_eq!(scale_seen.lock().unwrap_or_else(|e| e.into_inner()).as_str(), "4", "请求倍率应取 defaults.scale");
}

#[test]
fn test_offline_unc_source_does_not_block_local_export_or_backup_delete() {
    let (root, _paths, db, _book_id, _pages) = tmp_fix("unc-export");
    crate::db::repo_books::insert_imported_book(
        &db,
        crate::db::repo_books::NewBookInput {
            id: "unc-book".into(),
            title: "offline-nas".into(),
            source_type: "folder".into(),
            source_path: r"\\192.0.2.1\offline-share\manga".into(),
            language_hint: "ja".into(),
            sfx_policy: "skip".into(),
            pages: vec![crate::db::repo_books::NewPageInput {
                id: "unc-page".into(),
                page_index: 0,
                rel_path: "01.png".into(),
                width: 100,
                height: 100,
                is_webtoon_strip: false,
            }],
        },
    ).unwrap();
    let dest = root.join("local-export.zip");
    assert!(crate::export::export_fs::validate_export_output_path(&db, &dest).is_ok());
    let bk = crate::db::backup::create_backup(&db, false, "unc-del").unwrap();
    assert!(crate::db::backup::delete_backup(&db, &bk.filename).is_ok());
}
