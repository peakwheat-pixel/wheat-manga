use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::{ModelFileManifest, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine, UpscaleEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::CreateRegionInput;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{list_page_regions, update_page_inpaint_done, update_page_translate_result, BranchState};
use crate::db::repo_settings::set_setting;
use crate::db::repo_workbench::create_region;
use crate::error::AppResult;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig};
use crate::pipeline::region_ops::re_inpaint_single_region;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn reg_entry(id: &str, task: &str, backend: &str, arch: &str, ep: Option<String>) -> ModelPluginInfo {
    ModelPluginInfo {
        id: id.into(), name: id.into(), task: task.into(), backend: backend.into(), arch: arch.into(),
        languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1,
        files: vec![ModelFileManifest { role: "weights".into(), path: id.into(), sha256: None }],
        input: None, defaults: ep.map(|u| serde_json::json!({"endpoint": u})), has_secret: None, error: None,
    }
}

#[test]
fn test_r5_p1_06_overlap_ocr_fail_and_branch_err_preserves_ocr_stage() {
    let (root, paths, db) = tmp_fa("r5-p106");
    let dir = root.join("m");
    fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(40, 40, Rgb([90, 80, 70])).save(dir.join("01.png")).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // 框1 [0.1..0.35] 与 框2 [0.38..0.63] 间距仅 1px (< 5px 膨胀半径)，框2 OCR 失败同时翻译服务返回 500
    struct OverlapDet;
    impl DetectorEngine for OverlapDet {
        fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
            Ok(vec![
                DetectedRegion { bbox: [0.1, 0.2, 0.25, 0.5], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
                DetectedRegion { bbox: [0.38, 0.2, 0.25, 0.5], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
            ])
        }
    }
    struct HalfFailOcr;
    impl OcrEngine for HalfFailOcr {
        fn recognize_batch(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> { Ok(vec!["OK".into(); c.len()]) }
        fn recognize_batch_checked(&self, _: &[ImageBuffer], _: &str) -> AppResult<Vec<Result<String, String>>> {
            Ok(vec![Ok("原文甲".into()), Err("显存超限".into())])
        }
    }
    struct WhiteInp;
    impl InpaintEngine for WhiteInp {
        fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(ImageBuffer { width: rgb.width, height: rgb.height, rgb: vec![250; rgb.rgb.len()] }) }
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        if let Ok((mut s, _)) = lis.accept().await {
            let mut b = [0u8; 4096];
            let _ = s.read(&mut b).await;
            let _ = s.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr").await;
        }
    });
    let reg = vec![reg_entry("d", "detector", "ort", "rfdetr_seg", None), reg_entry("o", "ocr", "ort", "hayai_v2_7", None), reg_entry("i", "inpaint", "candle", "lama", None)];
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(OverlapDet)), Some("o"), Some(Arc::new(HalfFailOcr)), Some("i"), Some(Arc::new(WhiteInp)));
    let llm_cfg = LlmEndpointConfig { base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let cli = reqwest::Client::new();
    let pcfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &cli, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm_cfg, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None, retry_only_failed_branch: false, only_branch: None, active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i") };

    assert!(rt.block_on(run_single_page(&db, &page, &[], &pcfg)).is_err());
    // 即使框1 膨胀 5px 且翻译分支也失败：框2 首像素(16,16)仍为原图[90,80,70]，error_stage 必须为 ocr 且持久化了 ocr_failed
    let clean = image::open(paths.clean_cache_dir.join(&book.id).join(format!("{}.png", page.id))).unwrap().to_rgb8();
    assert_eq!(clean.get_pixel(16, 16).0, [90, 80, 70]);
    assert_eq!(clean.get_pixel(6, 16).0, [250, 250, 250]);
    let p_after = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(p_after.error_stage.as_deref(), Some("ocr"));
    let regs = list_page_regions(&db, &page.id).unwrap();
    assert!(regs[1].style_json.contains("ocr_failed"));
}

#[test]
fn test_r5_p1_07_two_round_missing_retry_and_legacy_done_warning() {
    let (root, _paths, db) = tmp_fa("r5-p107");
    let dir = root.join("m");
    fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(30, 30, Rgb([100, 100, 100])).save(dir.join("01.png")).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    struct TwoDet;
    impl DetectorEngine for TwoDet {
        fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
            Ok(vec![
                DetectedRegion { bbox: [0.05, 0.1, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
                DetectedRegion { bbox: [0.55, 0.1, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
            ])
        }
    }
    struct TwoOcr;
    impl OcrEngine for TwoOcr {
        fn recognize_batch(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> { Ok(vec!["原文A".into(), "原文B".into()][..c.len()].to_vec()) }
    }
    struct CountInp(Arc<AtomicUsize>);
    impl InpaintEngine for CountInp {
        fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(rgb.clone())
        }
    }
    let inp_cnt = Arc::new(AtomicUsize::new(0));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        for round in 0..3 {
            if let Ok((mut s, _)) = lis.accept().await {
                let mut b = [0u8; 4096];
                let _ = s.read(&mut b).await;
                let content = if round == 0 { r#"{"0":"译文甲"}"# } else { r#"{"0":"补译文乙"}"# };
                let body = serde_json::json!({"choices":[{"message":{"content": content}}]}).to_string();
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                let _ = s.write_all(resp.as_bytes()).await;
            }
        }
    });
    let reg = vec![reg_entry("d", "detector", "ort", "rfdetr_seg", None), reg_entry("o", "ocr", "ort", "hayai_v2_7", None), reg_entry("i", "inpaint", "candle", "lama", None)];
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(TwoDet)), Some("o"), Some(Arc::new(TwoOcr)), Some("i"), Some(Arc::new(CountInp(inp_cnt.clone()))));
    let llm_cfg = LlmEndpointConfig { base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let cli = reqwest::Client::new();

    let pcfg1 = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &cli, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm_cfg, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None, retry_only_failed_branch: false, only_branch: None, active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i") };
    assert!(rt.block_on(run_single_page(&db, &page, &[], &pcfg1)).is_err());
    assert_eq!(inp_cnt.load(Ordering::SeqCst), 1);

    let p_mid = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(p_mid.translate_status, "failed");
    assert_eq!(p_mid.inpaint_status, "done");
    // 擦除锁保留旧机器译文时仍应按持久化的漏翻 ID 补译。
    let missing = list_page_regions(&db, &page.id).unwrap()[1].clone();
    assert!(missing.style_json.contains("translation_pending"));
    db.write(move |c| {
        c.execute("UPDATE regions SET translated_text='旧译文', inpaint_locked=1 WHERE id=?1", [missing.id])?;
        Ok(())
    }).unwrap();

    let pcfg2 = PageRunConfig { retry_only_failed_branch: true, ..pcfg1 };
    rt.block_on(run_single_page(&db, &p_mid, &[], &pcfg2)).unwrap();
    assert_eq!(inp_cnt.load(Ordering::SeqCst), 1);
    let regs2 = list_page_regions(&db, &page.id).unwrap();
    assert_eq!(regs2[0].translated_text, "译文甲");
    assert_eq!(regs2[1].translated_text, "补译文乙");
    assert!(!regs2[1].style_json.contains("translation_pending"));

    // 模拟旧版数据库：translate_status='done' + "漏翻" 告警 + 原文回退(r1 manual_edited=0) + 保留手工框(r0 manual_edited=1)
    let r0_id = regs2[0].id.clone();
    let r1_id = regs2[1].id.clone();
    db.write(move |c| {
        c.execute("UPDATE regions SET translated_text = source_text, manual_edited = 1 WHERE id = ?1", [r0_id])?;
        c.execute("UPDATE regions SET translated_text = source_text, manual_edited = 0 WHERE id = ?1", [r1_id])?;
        Ok(())
    }).unwrap();
    update_page_translate_result(&db, page.id.clone(), BranchState::Done, Some("部分气泡漏翻（历史）".into())).unwrap();
    let p_legacy = list_pages(&db, &book.id).unwrap().pop().unwrap();
    rt.block_on(run_single_page(&db, &p_legacy, &[], &pcfg2)).unwrap();
    let regs3 = list_page_regions(&db, &page.id).unwrap();
    assert_eq!(regs3[0].translated_text, "原文A");
    assert_eq!(regs3[1].translated_text, "补译文乙");
    assert_eq!(inp_cnt.load(Ordering::SeqCst), 1);
}

#[test]
fn test_r5_p2_01_inflight_append_p2_07_force_lama_and_p2_12_async_nonblocking() {
    let (root, _paths, db) = tmp_fa("r5-p2");
    let dir = root.join("m");
    fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(24, 24, Rgb([120, 120, 120])).save(dir.join("01.png")).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let r = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.4, bbox_h: 0.4,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: Some("A".into()), translated_text: Some("甲".into()),
    }).unwrap();

    // P2-01: 慢速超分 append 进入在途后并发 finalize，finalize 必须等待其写完不漏页
    let entered = Arc::new(Barrier::new(2));
    struct SlowUp(Arc<Barrier>);
    impl UpscaleEngine for SlowUp {
        fn upscale(&self, rgb: &ImageBuffer, _: u8) -> AppResult<ImageBuffer> {
            self.0.wait();
            std::thread::sleep(Duration::from_millis(60));
            Ok(rgb.clone())
        }
    }
    let mgr = Arc::new(ExportManager::new());
    let out_zip = root.join("race.zip");
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id.clone(), export_format: "zip".into(), image_format: "png".into(),
        upscale_enabled: true, include_text: false,
    }, &out_zip).unwrap();
    let (m1, d1, s1, pid1, e1) = (mgr.clone(), db.clone(), sid.clone(), page.id.clone(), entered.clone());
    let th = std::thread::spawn(move || {
        m1.append_page(&d1, &s1, 0, pid1, 24, 24, png_bytes(24, 24, [1, 2, 3]), Some(Arc::new(SlowUp(e1)))).unwrap();
    });
    entered.wait();
    let res = mgr.finalize_session(&db, &sid).unwrap();
    th.join().unwrap();
    assert_eq!(res.page_count, 1);

    // P2-07: active.inpaint 指向不存在的 HTTP 插件时，re_inpaint_single_region(..., None) 显式强制走本地 Candle LaMa
    set_setting(&db, "model.active.inpaint".into(), serde_json::json!("http-missing")).unwrap();
    struct LocalInp;
    impl InpaintEngine for LocalInp {
        fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(rgb.clone()) }
    }
    let reg = vec![
        reg_entry("local-lama", "inpaint", "candle", "lama_fourier", None),
        reg_entry("http-missing", "inpaint", "http_plugin", "http", Some("http://127.0.0.1:9/dead".into())),
    ];
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(None, None, None, None, Some("local-lama"), Some(Arc::new(LocalInp)));
    let cur_rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    cur_rt.block_on(re_inpaint_single_region(&db, &hub, &reg, &r.id, None)).unwrap();

    // P2-12: 单线程 Tokio 下，一个操作在等单写者线程时，事件循环仍能推进别的任务。
    // 写者线程何时腾出由测试显式放行，不靠 sleep 对时序：放行之前操作不可能完成，这期间另一个任务要能跑完
    let (entered, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let (writer, entered_in, release_in) = (db.clone(), entered.clone(), release.clone());
    let holder = std::thread::spawn(move || {
        let _ = writer.write(move |_| { entered_in.wait(); release_in.wait(); Ok(()) });
    });
    entered.wait();
    let ticks = cur_rt.block_on(async {
        let (db_op, pid_op) = (db.clone(), page.id.clone());
        let op = tokio::spawn(async move {
            tokio::task::spawn_blocking(move || update_page_inpaint_done(&db_op, pid_op, "c.png".into())).await.unwrap().unwrap();
        });
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<usize>();
        tokio::spawn(async move {
            let mut cnt = 0usize;
            for _ in 0..8 { tokio::task::yield_now().await; cnt += 1; }
            let _ = done_tx.send(cnt);
        });
        let ticks = done_rx.await.unwrap();
        assert!(!op.is_finished(), "写者线程还被占着，操作不得完成");
        let release_gate = release.clone();
        tokio::task::spawn_blocking(move || release_gate.wait()).await.unwrap();
        op.await.unwrap();
        ticks
    });
    holder.join().unwrap();
    assert_eq!(ticks, 8, "等写锁期间事件循环必须能推进其他任务");
}
