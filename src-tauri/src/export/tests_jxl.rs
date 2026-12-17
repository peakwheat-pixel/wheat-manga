//! JPEG XL (`.jxl`) 无损导出、导入、解码、缩略图与 WebView2 转码全闭环单元测试

use std::fs::{self, File};
use std::io::Read;

use zip::ZipArchive;

use crate::db::repo_books::list_pages;
use crate::export::image_encode::InputPixelFormat;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::image_limits::decode_bounded;
use crate::media::importer::{import_archive, import_folder, is_supported_image};
use crate::media::jxl_codec::{
    encode_jxl_lossless_from_rgba, is_jxl_bytes, probe_jxl_dimensions, transcode_jxl_for_webview,
};
use crate::media::reader::read_page_raw;
use crate::media::thumb::read_or_create_page_thumb;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn make_textured_rgba(w: u32, h: u32, grayscale: bool, with_alpha: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut hval = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
            hval = (hval ^ (hval >> 13)).wrapping_mul(1_274_126_177);
            let n = (hval >> 24) as u8;
            let base = ((x * 3 + y * 5) & 0x7F) as u8;
            let r = base.wrapping_add(n & 0x3F);
            let a = if with_alpha && (x + y) % 5 == 0 { 180 } else { 255 };
            if grayscale {
                out.extend_from_slice(&[r, r, r, a]);
            } else {
                let g = base.wrapping_add((n >> 1) & 0x3F);
                let b = base.wrapping_add((n >> 2) & 0x3F);
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
    }
    out
}

#[test]
fn jxl_lossless_roundtrip_rgb_luma_and_rgba() {
    let (w, h) = (96u32, 96u32);
    // 1. 不透明彩图（走 RGB 3 通道）
    let color_rgba = make_textured_rgba(w, h, false, false);
    let color_jxl = encode_jxl_lossless_from_rgba(&color_rgba, w, h).unwrap();
    assert!(is_jxl_bytes(&color_jxl));
    assert_eq!(probe_jxl_dimensions(&color_jxl), Some((w, h)));
    assert_eq!(decode_bounded(&color_jxl).unwrap().to_rgba8().as_raw(), &color_rgba);

    // 2. 黑白灰阶漫画（自动降为单通道 Luma，体积显著小于同尺寸彩图）
    let gray_rgba = make_textured_rgba(w, h, true, false);
    let gray_jxl = encode_jxl_lossless_from_rgba(&gray_rgba, w, h).unwrap();
    assert_eq!(decode_bounded(&gray_jxl).unwrap().to_rgba8().as_raw(), &gray_rgba);
    assert!(gray_jxl.len() < color_jxl.len());

    // 3. 含透明通道 RGBA
    let alpha_rgba = make_textured_rgba(w, h, false, true);
    let alpha_jxl = encode_jxl_lossless_from_rgba(&alpha_rgba, w, h).unwrap();
    assert_eq!(decode_bounded(&alpha_jxl).unwrap().to_rgba8().as_raw(), &alpha_rgba);

    // 4. 畸形 JXL 字节应温和报错，不可 panic
    assert!(decode_bounded(&[0xFF, 0x0A, 0x00, 0x01]).is_err());
    assert!(is_supported_image(std::path::Path::new("0001.jxl")));
}

#[test]
fn jxl_cbz_export_then_reimport_thumb_and_webview_preview_closed_loop() {
    let (root, _paths, db) = tmp_fa("jxl-closed-loop");
    let src_dir = root.join("src-book");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(src_dir.join("01.png"), png_bytes(48, 64, [20, 40, 60])).unwrap();
    fs::write(src_dir.join("02.png"), png_bytes(48, 64, [80, 100, 120])).unwrap();
    let src_book = import_folder(&db, &src_dir, "ja".into(), "skip".into()).unwrap();
    let src_pages = list_pages(&db, &src_book.id).unwrap();

    // 1. 导出为 CBZ + 无损 JXL（通过 RGBA8 快路径）
    let out_cbz = root.join("exported_jxl.cbz");
    let mgr = ExportManager::new();
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: src_book.id.clone(),
        export_format: "cbz_flat".into(),
        image_format: "jxl_lossless".into(),
        upscale_enabled: false,
        include_text: true,
    }, &out_cbz).unwrap();

    let (w, h) = (48u32, 64u32);
    let px0 = make_textured_rgba(w, h, false, false);
    let px1 = make_textured_rgba(w, h, true, false);
    mgr.append_page_with_format(&db, &sid, 0, src_pages[0].id.clone(), w, h, px0.clone(), InputPixelFormat::Rgba8, None).unwrap();
    mgr.append_page_with_format(&db, &sid, 1, src_pages[1].id.clone(), w, h, px1.clone(), InputPixelFormat::Rgba8, None).unwrap();
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 2);

    // 校验 CBZ 内确实写入了 ComicInfo.xml 与 .jxl 页
    {
        let mut ar = ZipArchive::new(File::open(&out_cbz).unwrap()).unwrap();
        let names: Vec<String> = (0..ar.len()).map(|i| ar.by_index(i).unwrap().name().to_string()).collect();
        assert_eq!(names, vec!["ComicInfo.xml", "0001.jxl", "0002.jxl"]);
        let mut raw_jxl = Vec::new();
        ar.by_name("0001.jxl").unwrap().read_to_end(&mut raw_jxl).unwrap();
        assert!(is_jxl_bytes(&raw_jxl));
    }

    // 2. 将刚导出的 JXL CBZ 直接重新导入本软件，验证完整闭环
    let reimported = import_archive(&db, &out_cbz, "ja".into(), "skip".into()).unwrap();
    assert_eq!(reimported.page_count, 2);
    let re_pages = list_pages(&db, &reimported.id).unwrap();
    assert_eq!((re_pages[0].width, re_pages[0].height), (w as i64, h as i64));
    assert_eq!((re_pages[1].width, re_pages[1].height), (w as i64, h as i64));

    // 3. 验证原图直读（AI 流水线用）、逐像素无损还原、缩略图懒生成、以及 nm:// WebView2 预览转码
    let raw_payload = read_page_raw(&db, &re_pages[0].id).unwrap();
    assert_eq!(raw_payload.mime, "image/jxl");
    assert_eq!(decode_bounded(&raw_payload.bytes).unwrap().to_rgba8().as_raw(), &px0);
    let raw_gray = read_page_raw(&db, &re_pages[1].id).unwrap();
    assert_eq!(decode_bounded(&raw_gray.bytes).unwrap().to_rgba8().as_raw(), &px1);

    let thumb = read_or_create_page_thumb(&db, &re_pages[0].id).unwrap();
    assert!(!thumb.bytes.is_empty());
    assert!(thumb.mime == "image/jpeg" || thumb.mime == "image/webp" || thumb.mime == "image/png");

    let webview_png = transcode_jxl_for_webview(&raw_payload.bytes).unwrap();
    assert_eq!(&webview_png[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(decode_bounded(&webview_png).unwrap().to_rgba8().as_raw(), &px0);

    // 4. 验证裸磁盘 .jxl 文件夹导入也能正确识别尺寸
    let jxl_dir = root.join("jxl-folder");
    fs::create_dir_all(&jxl_dir).unwrap();
    fs::write(jxl_dir.join("page1.jxl"), &raw_payload.bytes).unwrap();
    let folder_book = import_folder(&db, &jxl_dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(folder_book.page_count, 1);
    let fp = list_pages(&db, &folder_book.id).unwrap();
    assert_eq!((fp[0].width, fp[0].height), (w as i64, h as i64));
}
