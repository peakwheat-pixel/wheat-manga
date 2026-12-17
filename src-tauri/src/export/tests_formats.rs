//! CBZ + ComicInfo.xml、WebP 有损/无损编码与 RGBA8 快路径单元测试

use std::fs::{self, File};
use std::io::Read;
use std::sync::Arc;
use std::time::Instant;

use zip::ZipArchive;

use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::db::models::ReadingStateItem;
use crate::db::repo_books::list_pages;
use crate::db::repo_reading::save_reading_state;
use crate::error::AppResult;
use crate::export::comic_info::{build_comic_info_xml, ExportBookMeta};
use crate::export::image_encode::InputPixelFormat;
use crate::export::types::ExportTarget;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;
use crate::tests_final_audit::{png_bytes, tmp_fa};

struct Mock2xUpscaler;

impl UpscaleEngine for Mock2xUpscaler {
    fn upscale(&self, rgb: &ImageBuffer, _scale: u8) -> AppResult<ImageBuffer> {
        let (ow, oh) = (rgb.width * 2, rgb.height * 2);
        let mut out = vec![0u8; (ow * oh * 3) as usize];
        for y in 0..oh {
            for x in 0..ow {
                let si = (((y / 2) * rgb.width + (x / 2)) * 3) as usize;
                let di = ((y * ow + x) * 3) as usize;
                let mut h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
                h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
                let n = (h >> 24) as u8;
                out[di] = rgb.rgb[si].wrapping_add(n & 0x3F);
                out[di + 1] = rgb.rgb[si + 1].wrapping_add((n >> 1) & 0x3F);
                out[di + 2] = rgb.rgb[si + 2].wrapping_add((n >> 2) & 0x3F);
            }
        }
        Ok(ImageBuffer { width: ow, height: oh, rgb: out })
    }
}

fn make_two_chapter_book(root: &std::path::Path, db: &crate::db::DbManager, dir_name: &str) -> String {
    let book_dir = root.join(dir_name);
    let ch1 = book_dir.join("第1话");
    let ch2 = book_dir.join("第2话");
    fs::create_dir_all(&ch1).unwrap();
    fs::create_dir_all(&ch2).unwrap();
    fs::write(ch1.join("01.png"), png_bytes(16, 16, [10, 20, 30])).unwrap();
    fs::write(ch1.join("02.png"), png_bytes(16, 16, [11, 21, 31])).unwrap();
    fs::write(ch2.join("01.png"), png_bytes(16, 16, [40, 50, 60])).unwrap();
    import_folder(db, &book_dir, "ja".into(), "skip".into()).unwrap().id
}

fn read_zip_text(ar: &mut ZipArchive<File>, name: &str) -> String {
    let mut s = String::new();
    ar.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

fn read_zip_bytes(ar: &mut ZipArchive<File>, name: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    ar.by_name(name).unwrap().read_to_end(&mut buf).unwrap();
    buf
}

#[test]
fn comic_info_xml_escapes_special_chars_and_maps_manga_direction() {
    let rtl_meta = ExportBookMeta {
        series: "A & B <测试>".into(),
        summary: "简介 \"引号\" & '单引号'\x07".into(),
        read_direction: "rtl".into(),
        is_webtoon: false,
    };
    let xml = build_comic_info_xml(&rtl_meta, "第 1 话 <序>", Some(1), 24, true);
    assert!(xml.contains("<Series>A &amp; B &lt;测试&gt;</Series>"));
    assert!(xml.contains("<Title>第 1 话 &lt;序&gt;</Title>"));
    assert!(xml.contains("<Number>1</Number>"));
    assert!(xml.contains("<Summary>简介 &quot;引号&quot; &amp; &apos;单引号&apos;</Summary>"));
    assert!(xml.contains("<PageCount>24</PageCount>"));
    assert!(xml.contains("<LanguageISO>zh</LanguageISO>"));
    assert!(xml.contains("<Manga>YesAndRightToLeft</Manga>"));
    assert!(!xml.contains('\x07'));

    let webtoon_meta = ExportBookMeta {
        series: "韩漫".into(),
        summary: String::new(),
        read_direction: "webtoon".into(),
        is_webtoon: true,
    };
    let wt_xml = build_comic_info_xml(&webtoon_meta, "韩漫", None, 10, false);
    assert!(!wt_xml.contains("<Number>"));
    assert!(!wt_xml.contains("<LanguageISO>"));
    assert!(wt_xml.contains("<Format>Webtoon</Format>"));
    assert!(wt_xml.contains("<Manga>No</Manga>"));
}

#[test]
fn export_cbz_and_chapter_cbzs_write_valid_comic_info_xml() {
    let (root, _paths, db) = tmp_fa("export-cbz-modes");
    let book_id = make_two_chapter_book(&root, &db, "测试漫画");
    save_reading_state(&db, ReadingStateItem {
        book_id: book_id.clone(),
        current_page_index: 0,
        scroll_offset_y: 0.0,
        read_direction: "rtl".into(),
        layout_mode: "single".into(),
        bookmarks_json: "[]".into(),
        updated_at: String::new(),
    }).unwrap();
    let pages = list_pages(&db, &book_id).unwrap();
    let mgr = ExportManager::new();

    // 1. 单包 CBZ（多话按目录 + 根目录 ComicInfo.xml）
    let single_cbz = root.join("book.cbz");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "cbz".into(), image_format: "png".into(),
        upscale_enabled: false, include_text: true,
    }, &single_cbz).unwrap();
    for (i, p) in pages.iter().enumerate() {
        mgr.append_page(&db, &sid, i, p.id.clone(), 16, 16, png_bytes(16, 16, [i as u8, 2, 3]), None).unwrap();
    }
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 3);
    let mut ar = ZipArchive::new(File::open(&single_cbz).unwrap()).unwrap();
    let names: Vec<String> = (0..ar.len()).map(|i| ar.by_index(i).unwrap().name().to_string()).collect();
    assert_eq!(names, vec!["ComicInfo.xml", "01 - 第1话/0001.png", "01 - 第1话/0002.png", "02 - 第2话/0001.png"]);
    let xml = read_zip_text(&mut ar, "ComicInfo.xml");
    assert!(xml.contains("<Series>测试漫画</Series>"));
    assert!(xml.contains("<PageCount>3</PageCount>"));
    assert!(xml.contains("<Manga>YesAndRightToLeft</Manga>"));
    assert!(!xml.contains("<Number>"));

    // 2. 分话独立 CBZ（每话自带独立 ComicInfo.xml 与章节号）
    let out_parent = root.join("cbz-multi");
    fs::create_dir_all(&out_parent).unwrap();
    let target = ExportTarget::capture_output_directory(out_parent, "CBZ分话", "测试漫画").unwrap();
    let expected_dir = target.path().to_path_buf();
    let token = mgr.path_grants().issue_target(target, Instant::now()).unwrap();
    let app_state = crate::state::AppState {
        db: db.clone(),
        model_registry: Arc::new(std::sync::RwLock::new(Vec::new())),
        engine_hub: Arc::new(crate::ai::engine_hub::EngineHub::new()),
        pipeline_cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        pipeline_lock: Arc::new(tokio::sync::Mutex::new(())),
        pipeline_lock_holder: Arc::new(std::sync::RwLock::new(None)),
        export_manager: Arc::new(ExportManager::new()),
    };
    let sid = mgr.begin_with_lease(&db, BeginExportInput {
        book_id, export_format: "chapter_cbzs".into(), image_format: "png".into(),
        upscale_enabled: false, include_text: true,
    }, &token, app_state.acquire_export().unwrap()).unwrap();
    for (i, p) in pages.iter().enumerate() {
        mgr.append_page(&db, &sid, i, p.id.clone(), 16, 16, png_bytes(16, 16, [i as u8, 8, 9]), None).unwrap();
    }
    assert_eq!(mgr.finalize_session(&db, &sid).unwrap().page_count, 3);
    let mut c1 = ZipArchive::new(File::open(expected_dir.join("01 - 第1话.cbz")).unwrap()).unwrap();
    let c1_xml = read_zip_text(&mut c1, "ComicInfo.xml");
    assert!(c1_xml.contains("<Title>第1话</Title>"));
    assert!(c1_xml.contains("<Number>1</Number>"));
    assert!(c1_xml.contains("<PageCount>2</PageCount>"));
    let mut c2 = ZipArchive::new(File::open(expected_dir.join("02 - 第2话.cbz")).unwrap()).unwrap();
    let c2_xml = read_zip_text(&mut c2, "ComicInfo.xml");
    assert!(c2_xml.contains("<Title>第2话</Title>"));
    assert!(c2_xml.contains("<Number>2</Number>"));
    assert!(c2_xml.contains("<PageCount>1</PageCount>"));
}

#[test]
fn export_webp_lossless_rgba8_fast_path_and_upscaled_lossy_webp() {
    let (root, _paths, db) = tmp_fa("export-webp-modes");
    let book_id = make_two_chapter_book(&root, &db, "编码测试");
    let pages = list_pages(&db, &book_id).unwrap();
    let mgr = ExportManager::new();

    // 构造 64x64 纹理 RGBA8 像素用于验证无损逐像素还原与有损体积优势
    let (w, h) = (64u32, 64u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&[((x * 5) & 0xFF) as u8, ((y * 7) & 0xFF) as u8, (((x ^ y) * 3) & 0xFF) as u8, 255]);
        }
    }

    // 1. webp_lossless + RGBA8 快路径：逐像素 100% 还原，且校验 VP8L 头
    let ll_cbz = root.join("lossless.cbz");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "cbz_flat".into(), image_format: "webp_lossless".into(),
        upscale_enabled: false, include_text: false,
    }, &ll_cbz).unwrap();
    assert!(mgr.append_page_with_format(
        &db, &sid, 0, pages[0].id.clone(), w, h, vec![1, 2, 3], InputPixelFormat::Rgba8, None,
    ).is_err());
    mgr.append_page_with_format(
        &db, &sid, 0, pages[0].id.clone(), w, h, rgba.clone(), InputPixelFormat::Rgba8, None,
    ).unwrap();
    mgr.finalize_session(&db, &sid).unwrap();
    let mut ar_ll = ZipArchive::new(File::open(&ll_cbz).unwrap()).unwrap();
    let ll_bytes = read_zip_bytes(&mut ar_ll, "0001.webp");
    assert_eq!(&ll_bytes[0..4], b"RIFF");
    assert_eq!(&ll_bytes[8..16], b"WEBPVP8L");
    let decoded = image::load_from_memory(&ll_bytes).unwrap().to_rgba8();
    assert_eq!(decoded.as_raw(), &rgba);

    // 2. 超分 + webp（有损 q=90）vs 超分 + webp_lossless：验证有损走 VP8 且显著更小
    let up: Arc<dyn UpscaleEngine> = Arc::new(Mock2xUpscaler);
    let up_lossy = root.join("up_lossy.cbz");
    let s1 = mgr.begin_session(&db, BeginExportInput {
        book_id: book_id.clone(), export_format: "cbz_flat".into(), image_format: "webp".into(),
        upscale_enabled: true, include_text: false,
    }, &up_lossy).unwrap();
    mgr.append_page_with_format(
        &db, &s1, 0, pages[0].id.clone(), w, h, rgba.clone(), InputPixelFormat::Rgba8, Some(up.clone()),
    ).unwrap();
    mgr.finalize_session(&db, &s1).unwrap();

    let up_ll = root.join("up_lossless.cbz");
    let s2 = mgr.begin_session(&db, BeginExportInput {
        book_id, export_format: "cbz_flat".into(), image_format: "webp_lossless".into(),
        upscale_enabled: true, include_text: false,
    }, &up_ll).unwrap();
    mgr.append_page_with_format(
        &db, &s2, 0, pages[0].id.clone(), w, h, rgba, InputPixelFormat::Rgba8, Some(up),
    ).unwrap();
    mgr.finalize_session(&db, &s2).unwrap();

    let lossy_bytes = read_zip_bytes(&mut ZipArchive::new(File::open(&up_lossy).unwrap()).unwrap(), "0001.webp");
    let up_ll_bytes = read_zip_bytes(&mut ZipArchive::new(File::open(&up_ll).unwrap()).unwrap(), "0001.webp");
    assert_eq!(&lossy_bytes[8..16], b"WEBPVP8 ");
    assert_eq!(&up_ll_bytes[8..16], b"WEBPVP8L");
    assert!(lossy_bytes.len() < up_ll_bytes.len());
}
