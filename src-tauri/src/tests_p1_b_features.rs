use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use image::RgbImage;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::{scan_models_dir, ModelFileManifest, ModelPluginInfo};
use crate::ai::traits::{
    DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine,
};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{get_book_summary, list_pages};
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_workbench::create_region;
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::orchestrator::select_target_pages;
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig, TranslationSource};

fn mock_registry(paths: &AppPaths) -> Vec<ModelPluginInfo> {
    let mk_dir = |sub: &str, id: &str, arch: &str, fname: &str| {
        let d = paths.models_dir.join(sub).join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(fname), b"stub").unwrap();
        ModelPluginInfo {
            id: id.into(),
            name: id.into(),
            task: sub.into(),
            backend: if sub == "inpaint" { "candle" } else { "ort" }.into(),
            arch: arch.into(),
            languages: vec!["ja".into()],
            dir_path: d.to_string_lossy().into(),
            weights_ready: true,
            sha256_verified: None,
            total_bytes: 4,
            files: vec![ModelFileManifest { role: "weights".into(), path: fname.into(), sha256: None }],
            input: None,
            defaults: None,
            has_secret: None,
            error: None,
        }
    };
    let _ = scan_models_dir(&paths.models_dir);
    vec![
        mk_dir("detector", "mock-det", "rfdetr_seg", "det.onnx"),
        mk_dir("ocr", "mock-ocr", "hayai_v2_7", "ocr.onnx"),
        mk_dir("inpaint", "mock-inp", "lama_fourier", "lama.safetensors"),
    ]
}

fn spawn_mock_llm_server(rt: &tokio::runtime::Runtime, reply_json: String) -> String {
    rt.block_on(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = serde_json::json!({ "choices": [{ "message": { "content": reply_json } }] }).to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    })
}

struct CountingDetector(Arc<AtomicUsize>);
impl DetectorEngine for CountingDetector {
    fn detect(&self, _img: &ImageBuffer, _lang: &str) -> AppResult<Vec<DetectedRegion>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(vec![DetectedRegion {
            bbox: [0.1, 0.1, 0.4, 0.25],
            polygon: None,
            mask_rle: None,
            panel_index: None,
            in_bubble: true,
            is_sfx: false,
            confidence: 0.9,
        }])
    }
}

struct CountingOcr(Arc<AtomicUsize>, &'static str);
impl OcrEngine for CountingOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _lang: &str) -> AppResult<Vec<String>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(vec![self.1.to_string(); crops.len()])
    }
}

struct WhiteInpainter(Arc<AtomicUsize>);
impl InpaintEngine for WhiteInpainter {
    fn inpaint(&self, img: &ImageBuffer, _mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(ImageBuffer {
            width: img.width,
            height: img.height,
            rgb: vec![255; img.rgb.len()],
        })
    }
}

#[test]
fn test_select_target_pages_with_indices_and_modes() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1b-select");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    for i in 1..=4 {
        RgbImage::from_pixel(40, 60, image::Rgb([200, 200, 200]))
            .save(src.join(format!("{i:02}.png")))
            .unwrap();
    }
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    db.write(|conn| {
        conn.execute("UPDATE pages SET status = 'done' WHERE page_index IN (0, 2)", [])?;
        conn.execute("UPDATE pages SET status = 'failed', translate_status = 'failed' WHERE page_index = 1", [])?;
        Ok(())
    }).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();

    let (inc, skipped) = select_target_pages(&pages, None, false, None, None);
    assert_eq!(skipped, 2);
    assert_eq!(inc.iter().map(|p| p.page_index).collect::<Vec<_>>(), vec![1, 3]);

    let (ranged, ranged_skip) = select_target_pages(&pages, None, false, Some(&[2, 0, 2, 99]), None);
    assert_eq!(ranged_skip, 0);
    assert_eq!(ranged.iter().map(|p| p.page_index).collect::<Vec<_>>(), vec![0, 2]);
}

#[test]
fn test_only_branch_step_modes_preserve_prior_state() {
    let root = crate::tests::TempDirGuard::new("nmv2-p1b-branches");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let reg = mock_registry(&paths);
    let db = Arc::new(DbManager::open(paths).unwrap());
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(80, 100, image::Rgb([120, 130, 140])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();

    let det_cnt = Arc::new(AtomicUsize::new(0));
    let ocr_cnt = Arc::new(AtomicUsize::new(0));
    let inp_cnt = Arc::new(AtomicUsize::new(0));
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(
        Some("mock-det"),
        Some(Arc::new(CountingDetector(det_cnt.clone()))),
        Some("mock-ocr"),
        Some(Arc::new(CountingOcr(ocr_cnt.clone(), "原文测试"))),
        Some("mock-inp"),
        Some(Arc::new(WhiteInpainter(inp_cnt.clone()))),
    );

    let rt = tokio::runtime::Runtime::new().unwrap();
    let base_url = spawn_mock_llm_server(&rt, r#"{"0":"译文测试"}"#.into());
    let llm = LlmEndpointConfig {
        base_url,
        model: "mock".into(),
        api_key: None,
        vlm_enabled: false,
        disable_thinking: false,
        review_translation: false,
        timeout_secs: 15,
    };
    let tpl = PromptTemplateItem {
        id: "t".into(),
        name: "t".into(),
        category: "ja_casual".into(),
        system_prompt: "{{glossary}}\n{{context}}".into(),
        user_prompt: "{{items}}".into(),
        is_builtin: false,
        updated_at: "0".into(),
    };
    let client = reqwest::Client::new();
    let book_sum = get_book_summary(&db, &book.id).unwrap().unwrap();
    let base_cfg = PageRunConfig {
        book: &book_sum,
        registry: &reg,
        hub: &hub,
        client: &client,
        translation: TranslationSource::Resolved(&llm, &tpl),
        glossary: &[],
        strategy: InpaintStrategy::Lama,
        mask_dilate_offset: 0,
        detector_conf_threshold: None,
        retry_only_failed_branch: false,
        only_branch: None,
        active_detector: Some("mock-det"),
        active_ocr: Some("mock-ocr"),
        active_inpaint: Some("mock-inp"),
    };

    let p0 = list_pages(&db, &book.id).unwrap().pop().unwrap();
    rt.block_on(run_single_page(&db, &p0, &[], &PageRunConfig { only_branch: Some(OnlyBranch::Detect), ..base_cfg })).unwrap();
    assert_eq!((det_cnt.load(Ordering::SeqCst), ocr_cnt.load(Ordering::SeqCst), inp_cnt.load(Ordering::SeqCst)), (1, 0, 0));
    let regs1 = list_page_regions(&db, &p0.id).unwrap();
    assert_eq!(regs1.len(), 1);
    assert_eq!(regs1[0].source_text, "");

    let p1 = list_pages(&db, &book.id).unwrap().pop().unwrap();
    rt.block_on(run_single_page(&db, &p1, &[], &PageRunConfig { only_branch: Some(OnlyBranch::Inpaint), ..base_cfg })).unwrap();
    assert_eq!(inp_cnt.load(Ordering::SeqCst), 1);
    assert_eq!(list_pages(&db, &book.id).unwrap()[0].inpaint_status, "done");

    let p2 = list_pages(&db, &book.id).unwrap().pop().unwrap();
    rt.block_on(run_single_page(&db, &p2, &[], &PageRunConfig { only_branch: Some(OnlyBranch::OcrTranslate), ..base_cfg })).unwrap();
    assert_eq!((det_cnt.load(Ordering::SeqCst), ocr_cnt.load(Ordering::SeqCst), inp_cnt.load(Ordering::SeqCst)), (1, 1, 1));
    let p3 = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!((p3.inpaint_status.as_str(), p3.translate_status.as_str()), ("done", "done"));
    assert_eq!(list_page_regions(&db, &p0.id).unwrap()[0].translated_text, "译文测试");

    let locked_reg = create_region(&db, CreateRegionInput {
        page_id: p0.id.clone(),
        bbox_x: 0.6,
        bbox_y: 0.6,
        bbox_w: 0.2,
        bbox_h: 0.2,
        in_bubble: true,
        is_sfx: false,
        writing_mode: "vertical".into(),
        source_text: Some("锁原文".into()),
        translated_text: Some("锁定译文".into()),
    }).unwrap();
    db.write(move |conn| {
        conn.execute("UPDATE regions SET translation_locked = 1 WHERE id = ?1", rusqlite::params![locked_reg.id])?;
        Ok(())
    }).unwrap();
    let p4 = list_pages(&db, &book.id).unwrap().pop().unwrap();
    rt.block_on(run_single_page(&db, &p4, &[], &PageRunConfig { only_branch: Some(OnlyBranch::Translate), ..base_cfg })).unwrap();
    assert_eq!((det_cnt.load(Ordering::SeqCst), ocr_cnt.load(Ordering::SeqCst)), (1, 1));
    assert!(list_page_regions(&db, &p0.id).unwrap().iter().any(|r| r.translated_text == "锁定译文"));
}
