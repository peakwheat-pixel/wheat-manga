use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use image::RgbImage;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::{scan_models_dir, ModelFileManifest, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::PromptTemplateItem;
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_page_status::{recover_interrupted_pages, update_page_mid_status};
use crate::db::repo_regions::{get_region, list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::orchestrator::select_target_pages;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig};

fn tmp_r4(name: &str) -> crate::tests::TempDirGuard {
    crate::tests::TempDirGuard::new(&format!("nmv2-r4-{name}"))
}

fn spawn_mock_llm_server(rt: &tokio::runtime::Runtime, reply_json: String) -> String {
    rt.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = serde_json::json!({ "choices": [{ "message": { "content": reply_json } }] }).to_string();
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    })
}

fn mock_registry(paths: &AppPaths) -> Vec<ModelPluginInfo> {
    let mk_dir = |sub: &str, id: &str, arch: &str, fname: &str| {
        let d = paths.models_dir.join(sub).join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(fname), b"stub").unwrap();
        ModelPluginInfo {
            id: id.into(), name: id.into(), task: sub.into(),
            backend: if sub == "inpaint" { "candle" } else { "ort" }.into(),
            arch: arch.into(), languages: vec!["ja".into()], dir_path: d.to_string_lossy().into(),
            weights_ready: true, sha256_verified: None, total_bytes: 4,
            files: vec![ModelFileManifest { role: "weights".into(), path: fname.into(), sha256: None }],
            input: None, defaults: None, has_secret: None, error: None,
        }
    };
    let _ = scan_models_dir(&paths.models_dir);
    vec![
        mk_dir("detector", "mock-det", "rfdetr_seg", "det.onnx"),
        mk_dir("ocr", "mock-ocr", "hayai_v2_7", "ocr.onnx"),
        mk_dir("inpaint", "mock-inp", "lama_fourier", "lama.safetensors"),
    ]
}

struct MockDet;
impl DetectorEngine for MockDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok(vec![DetectedRegion { bbox: [0.1, 0.1, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 }])
    }
}
struct FixedOcr(&'static str, Arc<AtomicBool>);
impl OcrEngine for FixedOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        self.1.store(true, Ordering::Relaxed);
        Ok(vec![self.0.to_string(); crops.len()])
    }
}
struct OkInp(Arc<AtomicBool>);
impl InpaintEngine for OkInp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
        self.0.store(true, Ordering::Relaxed);
        Ok(rgb.clone())
    }
}
struct PanicInp(Arc<AtomicBool>);
impl InpaintEngine for PanicInp {
    fn inpaint(&self, _: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
        self.0.store(true, Ordering::Relaxed);
        panic!("injected panic in inpaint");
    }
}

fn setup_book(root: &PathBuf) -> (AppPaths, Arc<DbManager>, crate::db::models::BookSummary, crate::db::models::PageItem) {
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(64, 64, image::Rgb([245, 245, 245])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    (paths, db, book, page)
}

#[test]
fn test_r4_n_p1_01_detected_interrupted_reruns_ocr_and_n_p1_02_empty_ocr_fails() {
    let root = tmp_r4("np1");
    let (paths, db, book, page) = setup_book(&root);
    let reg = mock_registry(&paths);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = reqwest::Client::new();
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };

    // N-P1-01: detected 中断后经 recover_interrupted_pages，重跑失败页必须触发 OCR
    replace_unlocked_regions(&db, page.id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    update_page_mid_status(&db, page.id.clone(), "detected".into()).unwrap();
    assert_eq!(recover_interrupted_pages(&db).unwrap(), 1);
    let recovered = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(recovered.error_stage.as_deref(), Some("ocr"));

    let ocr_called = Arc::new(AtomicBool::new(false));
    let inp_called = Arc::new(AtomicBool::new(false));
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("mock-det"), Some(Arc::new(MockDet)), Some("mock-ocr"), Some(Arc::new(FixedOcr("おはよう", ocr_called.clone()))), Some("mock-inp"), Some(Arc::new(OkInp(inp_called.clone()))));
    let base_url = spawn_mock_llm_server(&rt, r#"{"0":"早上好"}"#.into());
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let cfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &client, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None, retry_only_failed_branch: true, only_branch: None, active_detector: Some("mock-det"), active_ocr: Some("mock-ocr"), active_inpaint: Some("mock-inp") };
    rt.block_on(run_single_page(&db, &recovered, &[], &cfg)).unwrap();
    assert!(ocr_called.load(Ordering::Relaxed));
    assert!(inp_called.load(Ordering::Relaxed));
    let r_after = list_page_regions(&db, &page.id).unwrap();
    assert_eq!((r_after[0].source_text.as_str(), r_after[0].translated_text.as_str()), ("おはよう", "早上好"));

    // N-P1-02: OCR 对全部框返回空串必须判 status='failed', error_stage='ocr' 且不触发擦除
    let p_fresh = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let inp_called2 = Arc::new(AtomicBool::new(false));
    hub.seed_mock_engines(Some("mock-det"), Some(Arc::new(MockDet)), Some("mock-ocr"), Some(Arc::new(FixedOcr("", Arc::new(AtomicBool::new(false))))), Some("mock-inp"), Some(Arc::new(OkInp(inp_called2.clone()))));
    let cfg_full = PageRunConfig { retry_only_failed_branch: false, ..cfg };
    assert!(rt.block_on(run_single_page(&db, &p_fresh, &[], &cfg_full)).is_err());
    let p_fail = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!((p_fail.status.as_str(), p_fail.error_stage.as_deref()), ("failed", Some("ocr")));
    assert!(!inp_called2.load(Ordering::Relaxed));
    assert!(list_page_regions(&db, &page.id).unwrap()[0].style_json.contains("ocr_failed"));
    let paint_only = PageRunConfig {
        only_branch: Some(crate::pipeline::page_runner::OnlyBranch::Inpaint),
        translation: crate::pipeline::page_runner::TranslationSource::Stored {
            provider_id: Some("does-not-exist"), template_id: None,
        },
        ..cfg_full
    };
    assert!(rt.block_on(run_single_page(&db, &p_fail, &[], &paint_only)).is_err());
    assert!(!inp_called2.load(Ordering::Relaxed));
}

#[test]
fn test_r4_join_error_panic_e2e_and_partial_missing_translation() {
    let root = tmp_r4("e2e");
    let (paths, db, book, page) = setup_book(&root);
    let reg = mock_registry(&paths);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = reqwest::Client::new();
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };

    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: None, bbox_x: 0.4, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();
    db.write({
        let pid = page.id.clone();
        let (r0, r1) = (regs[0].id.clone(), regs[1].id.clone());
        move |c| {
            c.execute("UPDATE regions SET source_text = 'A' WHERE id = ?1", rusqlite::params![r0])?;
            c.execute("UPDATE regions SET source_text = 'B' WHERE id = ?1", rusqlite::params![r1])?;
            c.execute("UPDATE pages SET status='ocr_done' WHERE id = ?1", rusqlite::params![pid])?;
            Ok(())
        }
    }).unwrap();

    // 真实把 PanicInp 注入 EngineHub 执行 run_single_page，验证 JoinError 落盘 inpaint_status='failed' 且保留 translate_status='done' + 部分漏翻提示
    let hub = Arc::new(EngineHub::new());
    let panic_hit = Arc::new(AtomicBool::new(false));
    hub.seed_mock_engines(None, None, None, None, Some("mock-inp"), Some(Arc::new(PanicInp(panic_hit.clone()))));
    let base_url = spawn_mock_llm_server(&rt, r#"{"0":"甲"}"#.into());
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let p_cur = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let cfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &client, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None, retry_only_failed_branch: true, only_branch: None, active_detector: None, active_ocr: None, active_inpaint: Some("mock-inp") };
    assert!(rt.block_on(run_single_page(&db, &p_cur, &[], &cfg)).is_err());
    assert!(panic_hit.load(Ordering::Relaxed));

    let p_after = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(p_after.translate_status, "failed");
    assert_eq!(p_after.inpaint_status, "failed");
    assert!(p_after.error_message.as_deref().is_some_and(|m| m.contains("漏翻")));
    assert_eq!(get_region(&db, &regs[0].id).unwrap().unwrap().translated_text, "甲");
    assert_eq!(get_region(&db, &regs[1].id).unwrap().unwrap().translated_text, "");
    let (retry_list, _) = select_target_pages(&[p_after], None, true, None, None);
    assert_eq!(retry_list.len(), 1);
}
