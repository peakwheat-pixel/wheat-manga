//! 效率优化专项回归测试：整卷分阶段调度顺序、跨页 OCR 聚批、阶段断点续跑、分簇擦除零越界与纯文字跳过解码。

use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{
    DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer,
    OcrEngine,
};
use crate::ai::translate::LlmEndpointConfig;
use crate::ai::translation_mode::TranslationMode;
use crate::db::models::PromptTemplateItem;
use crate::db::repo_books::{get_book_summary, list_pages};
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, DetectedRegionInsert};
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::inpaint_crop::{run_page_inpaint_filtered, PageInpaintJob};
use crate::pipeline::orchestrator::BookPipelineParams;
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig, TranslationSource};
use crate::pipeline::staggered::run_staggered_core;
use crate::tests_final_audit::tmp_fa;

struct TraceDet {
    log: Arc<Mutex<Vec<&'static str>>>,
    count: Arc<AtomicUsize>,
}
impl DetectorEngine for TraceDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.log.lock().unwrap().push("det");
        Ok(vec![DetectedRegion {
            bbox: [0.1, 0.1, 0.25, 0.25], polygon: None, mask_rle: None, panel_index: None,
            in_bubble: true, is_sfx: false, confidence: 0.92,
        }])
    }
}

struct TraceCrossOcr {
    log: Arc<Mutex<Vec<&'static str>>>,
    batch_sizes: Arc<Mutex<Vec<usize>>>,
}
impl OcrEngine for TraceCrossOcr {
    fn supports_cross_page_batch(&self) -> bool { true }
    fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        self.log.lock().unwrap().push("ocr");
        self.batch_sizes.lock().unwrap().push(crops.len());
        Ok((0..crops.len()).map(|i| format!("hello line {i}")).collect())
    }
}

struct TraceInp {
    log: Arc<Mutex<Vec<&'static str>>>,
    seen_dims: Arc<Mutex<Vec<(u32, u32)>>>,
}
impl InpaintEngine for TraceInp {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        self.log.lock().unwrap().push("inp");
        self.seen_dims.lock().unwrap().push((rgb.width, rgb.height));
        let mut out = rgb.rgb.clone();
        for (i, &mv) in mask.data.iter().enumerate() {
            if mv > 127 {
                out[i * 3..i * 3 + 3].copy_from_slice(&[240, 240, 240]);
            }
        }
        Ok(ImageBuffer { width: rgb.width, height: rgb.height, rgb: out })
    }
}

fn mock_reg() -> Vec<ModelPluginInfo> {
    let mk = |id: &str, task: &str, backend: &str, arch: &str| ModelPluginInfo {
        id: id.into(), name: id.into(), task: task.into(), backend: backend.into(), arch: arch.into(),
        languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: Some(true),
        total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None,
    };
    vec![mk("d", "detector", "ort", "rfdetr_seg"), mk("o", "ocr", "ort", "hayai_v2_7"), mk("i", "inpaint", "candle", "lama")]
}

fn tpl() -> PromptTemplateItem {
    PromptTemplateItem {
        id: "t".into(), name: "t".into(), category: "en_webtoon".into(),
        system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new(),
    }
}

fn spawn_ok_llm(rt: &tokio::runtime::Runtime) -> String {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        while let Ok((mut sock, _)) = lis.accept().await {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"choices":[{"message":{"content":"{\"0\":\"你好\"}"}}]}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    format!("http://{addr}/v1")
}

#[test]
fn staggered_visual_runs_phase_batched_with_cross_page_ocr() {
    let (root, _paths, db) = tmp_fa("eff-phase");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=3 {
        RgbImage::from_pixel(80, 80, Rgb([120, 120, 120])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "en".into(), "skip".into()).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let det_cnt = Arc::new(AtomicUsize::new(0));
    let batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let dims = Arc::new(Mutex::new(Vec::new()));
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(
        Some("d"), Some(Arc::new(TraceDet { log: log.clone(), count: det_cnt.clone() })),
        Some("o"), Some(Arc::new(TraceCrossOcr { log: log.clone(), batch_sizes: batch_sizes.clone() })),
        Some("i"), Some(Arc::new(TraceInp { log: log.clone(), seen_dims: dims })),
    );
    let llm = LlmEndpointConfig {
        base_url: spawn_ok_llm(&rt), model: "m".into(), api_key: None,
        mode: TranslationMode::Text, provider_id: None, disable_thinking: false, timeout_secs: 15,
    };
    let t = tpl();
    let summary = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &book.id, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();

    assert_eq!((summary.succeeded, summary.failed, summary.canceled), (3, 0, false));
    assert_eq!(det_cnt.load(Ordering::SeqCst), 3);
    assert_eq!(batch_sizes.lock().unwrap().as_slice(), &[3], "3 页应合并进同一次跨页 OCR 宏批");
    assert_eq!(log.lock().unwrap().as_slice(), &["det", "det", "det", "ocr", "inp", "inp", "inp"], "必须严格按 1A 全检 → 1B 跨页OCR → 1C 全擦 顺序执行");
    assert!(list_pages(&db, &book.id).unwrap().iter().all(|p| p.status == "done"));
}

#[test]
fn staggered_resumes_from_detected_and_ocr_done_checkpoints() {
    let (root, _paths, db) = tmp_fa("eff-resume");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=3 {
        RgbImage::from_pixel(80, 80, Rgb([140, 140, 140])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "en".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    // P0: 已检测（status=detected），应跳过 1A 直接进 1B；P1: 已 OCR（status=ocr_done），应跳过 1A/1B 直接进 1C；P2: pending
    replace_unlocked_regions(&db, pages[0].id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
    }]).unwrap();
    let r1 = replace_unlocked_regions(&db, pages[1].id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
    }]).unwrap();
    db.write({
        let (p0, p1, rid1) = (pages[0].id.clone(), pages[1].id.clone(), r1[0].id.clone());
        move |c| {
            c.execute("UPDATE pages SET status='detected' WHERE id=?1", [p0])?;
            c.execute("UPDATE regions SET source_text='already ocr' WHERE id=?1", [rid1])?;
            c.execute("UPDATE pages SET status='ocr_done' WHERE id=?1", [p1])?;
            Ok(())
        }
    }).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let det_cnt = Arc::new(AtomicUsize::new(0));
    let batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let dims = Arc::new(Mutex::new(Vec::new()));
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(
        Some("d"), Some(Arc::new(TraceDet { log: log.clone(), count: det_cnt.clone() })),
        Some("o"), Some(Arc::new(TraceCrossOcr { log: log.clone(), batch_sizes: batch_sizes.clone() })),
        Some("i"), Some(Arc::new(TraceInp { log: log.clone(), seen_dims: dims })),
    );
    let llm = LlmEndpointConfig {
        base_url: spawn_ok_llm(&rt), model: "m".into(), api_key: None,
        mode: TranslationMode::Text, provider_id: None, disable_thinking: false, timeout_secs: 15,
    };
    let t = tpl();
    let summary = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &book.id, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();

    assert_eq!((summary.succeeded, summary.failed), (3, 0));
    assert_eq!(det_cnt.load(Ordering::SeqCst), 1, "仅 P2 应跑检测");
    assert_eq!(batch_sizes.lock().unwrap().as_slice(), &[2], "仅 P0 与 P2 应跑 OCR");
}

#[test]
fn clustered_inpaint_preserves_pixels_outside_mask_and_crops_webtoon() {
    let (root, _paths, db) = tmp_fa("eff-cluster");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    let (w, h) = (1080u32, 2400u32);
    RgbImage::from_pixel(w, h, Rgb([33, 66, 99])).save(dir.join("01.png")).unwrap();
    let book = import_folder(&db, &dir, "en".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let regions = replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.05, bbox_w: 0.15, bbox_h: 0.03, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: None, bbox_x: 0.6, bbox_y: 0.88, bbox_w: 0.15, bbox_h: 0.03, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into() },
    ]).unwrap();
    let raw_rgb = ImageBuffer { width: w, height: h, rgb: vec![33u8, 66, 99].repeat((w * h) as usize) };
    let dims = Arc::new(Mutex::new(Vec::new()));
    let inp = Arc::new(TraceInp { log: Arc::new(Mutex::new(Vec::new())), seen_dims: dims.clone() });
    let job = PageInpaintJob {
        book_id: &book.id, page_id: &page.id, existing_clean_rel: None, raw_rgb: &raw_rgb,
        regions: &regions, rle_map: None, sfx_skip: true, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    let rel = run_page_inpaint_filtered(&db, &job, None, None, || Ok(inp)).unwrap();
    let seen = dims.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "上下两个远距气泡应拆成 2 个紧凑簇");
    assert!(seen.iter().all(|&(cw, ch)| cw < w && ch < h / 2), "分簇裁剪尺寸应远小于整张条漫: {seen:?}");

    let abs = db.paths().resolve_clean_image(&rel).unwrap();
    let out_img = image::open(abs).unwrap().to_rgb8();
    // 页面正中央无气泡区域必须逐像素 0 改动
    assert_eq!(out_img.get_pixel(540, 1200).0, [33, 66, 99]);
    // 顶部气泡中心必须已被修复
    assert_eq!(out_img.get_pixel(180, 150).0, [240, 240, 240]);
}

#[test]
fn pure_text_translate_skips_raw_image_decode() {
    let (root, _paths, db) = tmp_fa("eff-skip-decode");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    let img_path = dir.join("01.png");
    RgbImage::from_pixel(60, 60, Rgb([100, 100, 100])).save(&img_path).unwrap();
    let book_sum = import_folder(&db, &dir, "en".into(), "skip".into()).unwrap();
    let book = get_book_summary(&db, &book_sum.id).unwrap().unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.4, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
    }]).unwrap();
    db.write({
        let rid = regs[0].id.clone();
        move |c| { c.execute("UPDATE regions SET source_text='Good morning' WHERE id=?1", [rid])?; Ok(()) }
    }).unwrap();
    // 删掉原图：纯文字翻译分支不得再去读盘解码整张原图
    fs::remove_file(&img_path).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let llm = LlmEndpointConfig {
        base_url: spawn_ok_llm(&rt), model: "m".into(), api_key: None,
        mode: TranslationMode::Text, provider_id: None, disable_thinking: false, timeout_secs: 15,
    };
    let t = tpl();
    let client = crate::security::endpoint::client_for_url(&llm.base_url).unwrap();
    let hub = Arc::new(EngineHub::new());
    let cfg = PageRunConfig {
        book: &book, registry: &[], hub: &hub, client: &client,
        translation: TranslationSource::Resolved(&llm, &t), glossary: &[],
        strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None,
        retry_only_failed_branch: false, only_branch: Some(OnlyBranch::Translate),
        active_detector: None, active_ocr: None, active_inpaint: None,
    };
    rt.block_on(run_single_page(&db, &page, &[], &cfg)).unwrap();
    assert_eq!(list_page_regions(&db, &page.id).unwrap()[0].translated_text, "你好");
}
