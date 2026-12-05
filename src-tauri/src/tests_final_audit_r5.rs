use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::sync::Arc;

use lopdf::content::Content;
use lopdf::{dictionary, Document, Stream};
use rusqlite::Connection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::ai::engine_hub::EngineHub;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::backup::{create_backup, restore_backup};
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::{CreateRegionInput, UpdateRegionInput};
use crate::db::repo_books::list_pages;
use crate::db::repo_workbench::{create_region, update_region};
use crate::error::AppResult;
use crate::export::pdf_text::PdfTextRun;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::{import_archive, import_folder, import_pdf};
use crate::media::reader::read_page_raw;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig};
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn parse_sfnt_tables(ttf: &[u8]) -> HashMap<[u8; 4], (usize, usize)> {
    let n = u16::from_be_bytes([ttf[4], ttf[5]]) as usize;
    let mut map = HashMap::new();
    for i in 0..n {
        let off = 12 + i * 16;
        let tag: [u8; 4] = ttf[off..off + 4].try_into().unwrap();
        let t_off = u32::from_be_bytes(ttf[off + 8..off + 12].try_into().unwrap()) as usize;
        let t_len = u32::from_be_bytes(ttf[off + 12..off + 16].try_into().unwrap()) as usize;
        map.insert(tag, (t_off, t_len));
    }
    map
}

fn decode_pdf_extracted_text(doc: &Document) -> String {
    let mut cid_to_str: HashMap<u16, String> = HashMap::new();
    let mut all = String::new();
    for obj in doc.objects.values() {
        if let Ok(st) = obj.as_stream() {
            if let Ok(raw) = st.decompressed_content().or_else(|_| Ok::<_, lopdf::Error>(st.content.clone())) {
                let s = String::from_utf8_lossy(&raw);
                if s.contains("beginbfchar") {
                    for line in s.lines() {
                        let parts: Vec<&str> = line.split_whitespace().collect();
                        if parts.len() == 2 && parts[0].starts_with('<') && parts[1].starts_with('<') {
                            let c = u16::from_str_radix(parts[0].trim_matches(|ch| ch == '<' || ch == '>'), 16).unwrap_or(0);
                            let h = parts[1].trim_matches(|ch| ch == '<' || ch == '>');
                            let units: Vec<u16> = (0..h.len()).step_by(4).filter_map(|i| u16::from_str_radix(&h[i..i + 4], 16).ok()).collect();
                            cid_to_str.insert(c, String::from_utf16_lossy(&units));
                        }
                    }
                }
            }
        }
    }
    for pid in doc.get_pages().into_values() {
        if let Ok(raw) = doc.get_page_content(pid) {
            if let Ok(c) = Content::decode(&raw) {
                for op in c.operations {
                    if op.operator == "Tj" {
                        if let Some(lopdf::Object::String(bytes, _)) = op.operands.first() {
                            for pair in bytes.chunks_exact(2) {
                                let cid = u16::from_be_bytes([pair[0], pair[1]]);
                                if let Some(ch) = cid_to_str.get(&cid) {
                                    all.push_str(ch);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    all
}

#[test]
fn test_r5_p0_01_hardlink_and_mid_export_import_protection() {
    let (root, _paths, db) = tmp_fa("r5-p0");
    let zip_orig = root.join("orig.zip");
    {
        let mut z = ZipWriter::new(File::create(&zip_orig).unwrap());
        z.start_file("01.png", SimpleFileOptions::default()).unwrap();
        z.write_all(&png_bytes(16, 16, [11, 22, 33])).unwrap();
        z.finish().unwrap();
    }
    let book = import_archive(&db, &zip_orig, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();

    let alias_path = root.join("alias_link.zip");
    fs::hard_link(&zip_orig, &alias_path).unwrap();
    let mgr = ExportManager::new();
    let err = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: alias_path.to_string_lossy().to_string(), upscale_enabled: false, include_text: false,
    }).unwrap_err();
    assert!(err.to_string().contains("覆盖") || err.to_string().contains("同一物理文件"));

    let mid_zip = root.join("mid_import.zip");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id, export_format: "zip".into(), image_format: "png".into(),
        output_path: mid_zip.to_string_lossy().to_string(), upscale_enabled: false, include_text: false,
    }).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 16, 16, png_bytes(16, 16, [44, 55, 66]), None).unwrap();

    // 在 finalize 前把目标路径先写成一个漫画 ZIP 并导入书架，commit 边界必须拦截覆盖
    {
        let mut z = ZipWriter::new(File::create(&mid_zip).unwrap());
        z.start_file("01.png", SimpleFileOptions::default()).unwrap();
        z.write_all(&png_bytes(16, 16, [99, 88, 77])).unwrap();
        z.finish().unwrap();
    }
    let saved_mid = fs::read(&mid_zip).unwrap();
    let _b2 = import_archive(&db, &mid_zip, "ja".into(), "skip".into()).unwrap();
    assert!(mgr.finalize_session(&db, &sid).is_err());
    assert_eq!(fs::read(&mid_zip).unwrap(), saved_mid);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r5_p1_01_http200_malformed_json_and_p1_02_incomplete_schema_restore() {
    let (root, paths, db) = tmp_fa("r5-p101");
    let dir = root.join("manga");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("01.png"), png_bytes(20, 20, [10, 10, 10])).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        if let Ok((mut s, _)) = lis.accept().await {
            let mut b = [0u8; 4096];
            let _ = s.read(&mut b).await;
            let body = r#"{"choices":"SECRET_KEY_200_LEAK"}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    struct OneDet;
    impl DetectorEngine for OneDet {
        fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
            Ok(vec![DetectedRegion { bbox: [0.1, 0.1, 0.5, 0.5], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 }])
        }
    }
    struct OneOcr;
    impl OcrEngine for OneOcr {
        fn recognize_batch(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> { Ok(vec!["あ".into(); c.len()]) }
    }
    struct NoopInp;
    impl InpaintEngine for NoopInp {
        fn inpaint(&self, img: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(img.clone()) }
    }
    let reg = vec![
        crate::ai::registry::ModelPluginInfo { id: "d".into(), name: "d".into(), task: "detector".into(), backend: "ort".into(), arch: "rfdetr_seg".into(), languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None },
        crate::ai::registry::ModelPluginInfo { id: "o".into(), name: "o".into(), task: "ocr".into(), backend: "ort".into(), arch: "hayai_v2_7".into(), languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None },
        crate::ai::registry::ModelPluginInfo { id: "i".into(), name: "i".into(), task: "inpaint".into(), backend: "candle".into(), arch: "lama".into(), languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None },
    ];
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(OneDet)), Some("o"), Some(Arc::new(OneOcr)), Some("i"), Some(Arc::new(NoopInp)));
    let llm_cfg = LlmEndpointConfig { base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: Some("SECRET_KEY_200_LEAK".into()), vlm_enabled: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let cli = reqwest::Client::new();
    let pcfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &cli, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm_cfg, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, retry_only_failed_branch: false, only_branch: None, active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i") };
    let err = rt.block_on(run_single_page(&db, &page, &[], &pcfg)).unwrap_err();
    assert!(!err.to_string().contains("SECRET_KEY_200_LEAK"));
    let p_row = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert!(!p_row.error_message.unwrap_or_default().contains("SECRET_KEY_200_LEAK"));

    // P1-02: 8 张同名表但缺业务列被拒绝 + 清单与缓存目录不一致被拒绝
    let bad_cols_db = root.join("bad_cols.sqlite");
    let c = Connection::open(&bad_cols_db).unwrap();
    for t in ["books", "pages", "regions", "glossary_terms", "prompt_templates", "issue_markers", "reading_state", "app_settings"] {
        c.execute(&format!("CREATE TABLE {t} (id TEXT);"), []).unwrap();
    }
    drop(c);
    let bad_zip = paths.backups_dir.join("missing_cols.zip");
    {
        let mut z = ZipWriter::new(File::create(&bad_zip).unwrap());
        z.start_file("library.sqlite", SimpleFileOptions::default()).unwrap();
        z.write_all(&fs::read(&bad_cols_db).unwrap()).unwrap();
        z.finish().unwrap();
    }
    assert!(restore_backup(&db, "missing_cols.zip").unwrap_err().to_string().contains("缺少必要业务列"));

    let valid_bkp = create_backup(&db, false, "test").unwrap();
    let mismatch_zip = paths.backups_dir.join("mismatch_manifest.zip");
    {
        let mut src_a = zip::ZipArchive::new(File::open(paths.backups_dir.join(&valid_bkp.filename)).unwrap()).unwrap();
        let mut dst = ZipWriter::new(File::create(&mismatch_zip).unwrap());
        let mut sql_buf = Vec::new();
        std::io::Read::read_to_end(&mut src_a.by_name("library.sqlite").unwrap(), &mut sql_buf).unwrap();
        dst.start_file("library.sqlite", SimpleFileOptions::default()).unwrap();
        dst.write_all(&sql_buf).unwrap();
        dst.start_file("manifest.json", SimpleFileOptions::default()).unwrap();
        dst.write_all(br#"{"schema_version":1,"includes_clean_cache":true}"#).unwrap();
        dst.finish().unwrap();
    }
    assert!(restore_backup(&db, "mismatch_manifest.zip").unwrap_err().to_string().contains("不一致"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r5_p1_03_pdf_composite_rejection_and_p1_04_05_font_tounicode_extract() {
    let (root, _paths, db) = tmp_fa("r5-pdf");
    let build_pdf_with_ops = |name: &str, ops: &[u8]| {
        let p = root.join(name);
        let mut d = Document::with_version("1.4");
        let pid = d.new_object_id();
        let mut im = Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => 4, "Height" => 4, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8 }, vec![180_u8; 4 * 4 * 3]);
        let _ = im.compress();
        let iid = d.add_object(im);
        let res = d.add_object(dictionary! { "XObject" => dictionary! { "Im0" => iid } });
        let cid = d.add_object(Stream::new(dictionary! {}, ops.to_vec()));
        let pg = d.add_object(dictionary! { "Type" => "Page", "Parent" => pid, "MediaBox" => vec![0.into(), 0.into(), 4.into(), 4.into()], "Resources" => res, "Contents" => cid });
        let cat = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pid });
        d.objects.insert(pid, dictionary! { "Type" => "Pages", "Kids" => vec![pg.into()], "Count" => 1 }.into());
        d.trailer.set("Root", cat);
        d.save(&p).unwrap();
        p
    };
    assert!(import_pdf(&db, &build_pdf_with_ops("rep.pdf", b"/Im0 Do /Im0 Do"), "ja".into(), "skip".into()).is_err());
    assert!(import_pdf(&db, &build_pdf_with_ops("vis_txt.pdf", b"/Im0 Do BT /F1 12 Tf (abc) Tj ET"), "ja".into(), "skip".into()).is_err());
    assert!(import_pdf(&db, &build_pdf_with_ops("vec_draw.pdf", b"/Im0 Do 0 0 m 4 4 l S"), "ja".into(), "skip".into()).is_err());

    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("01.png"), png_bytes(32, 32, [255, 255, 255])).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let r = create_region(&db, CreateRegionInput {
        page_id: pages[0].id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.8, bbox_h: 0.8,
        in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
        source_text: Some("x".into()), translated_text: Some("旧库文本".into()),
    }).unwrap();

    let mgr = ExportManager::new();
    let out_pdf = root.join("searchable_cjk.pdf");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id, export_format: "pdf".into(), image_format: "png".into(),
        output_path: out_pdf.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    // 页面只有 32px（24pt）宽：步进要让全部字符落在页内，完全在页外的字不会进入文本层
    mgr.set_page_text(&db, &sid, 0, pages[0].id.clone(), vec![PdfTextRun {
        text: "你好世界東京ABC-123𠮷😀".into(), x: 0.1, y: 0.2, font_size: 16.0, rotation: 0.0, vertical: false, step_y: 20.0,
        advances: vec![1.4; 15],
    }]).unwrap();
    update_region(&db, UpdateRegionInput {
        id: r.id, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.8, bbox_h: 0.8, in_bubble: true, is_sfx: false,
        source_text: "x".into(), translated_text: "篡改后文本".into(), font_family: None, font_size: None,
        writing_mode: "horizontal".into(), text_color: "#000".into(), stroke_color: None, bg_color: None,
        stroke_width: 0.0, rotation: 0.0, line_height: 1.2, letter_spacing: 0.0, text_align: "center".into(),
        inpaint_mode: "lama".into(), translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: true,
    }).unwrap();
    mgr.append_page(&db, &sid, 0, pages[0].id.clone(), 32, 32, read_page_raw(&db, &pages[0].id).unwrap().bytes, None).unwrap();
    mgr.finalize_session(&db, &sid).unwrap();

    // 校验字体 OS/2=86字节、numGlyphs >= GID+1、显式 CIDToGIDMap 流、真实 ToUnicode 解码及导出的双层 PDF 可再次导入
    let doc = Document::load(&out_pdf).unwrap();
    assert_eq!(doc.version, "1.5");
    let extracted = decode_pdf_extracted_text(&doc);
    assert!(extracted.contains("你好世界東京ABC-123𠮷😀") && !extracted.contains("篡改后文本"));

    let font_ref = doc.objects.values().find_map(|o| o.as_dict().ok().and_then(|d| d.get(b"FontFile2").ok()?.as_reference().ok())).unwrap();
    let font_stream = doc.get_object(font_ref).unwrap().as_stream().unwrap();
    let ttf = font_stream.decompressed_content().unwrap_or_else(|_| font_stream.content.clone());
    let tbls = parse_sfnt_tables(&ttf);
    assert_eq!(tbls[b"OS/2"].1, 86);
    let maxp_off = tbls[b"maxp"].0;
    let num_glyphs = u16::from_be_bytes([ttf[maxp_off + 4], ttf[maxp_off + 5]]);
    let map_ref = doc.objects.values().find_map(|o| o.as_dict().ok().and_then(|d| d.get(b"CIDToGIDMap").ok()?.as_reference().ok())).unwrap();
    let cid_stream = doc.get_object(map_ref).unwrap().as_stream().unwrap();
    let cid_map_bytes = cid_stream.decompressed_content().unwrap_or_else(|_| cid_stream.content.clone());
    assert!(cid_map_bytes.chunks_exact(2).all(|p| u16::from_be_bytes([p[0], p[1]]) < num_glyphs));
    assert!(import_pdf(&db, &out_pdf, "ja".into(), "skip".into()).is_ok());

    let _ = fs::remove_dir_all(root);
}
