use std::fs;
use std::sync::Arc;

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::http_plugin::HttpUpscalePlugin;
use crate::ai::registry::{ModelFileManifest, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine, UpscaleEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::commands::settings::validate_setting_key;
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::{CreateRegionInput, UpdateRegionInput};
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::{create_region, update_region};
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig};
use crate::pipeline::region_ops::re_inpaint_single_region;
use crate::tests_final_audit::{png_bytes, tmp_fa};

struct Fill250Inp;
impl InpaintEngine for Fill250Inp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
        Ok(ImageBuffer { width: rgb.width, height: rgb.height, rgb: vec![250; rgb.rgb.len()] })
    }
}

fn mock_reg_3() -> Vec<ModelPluginInfo> {
    let mk = |id: &str, task: &str, backend: &str, arch: &str| ModelPluginInfo {
        id: id.into(), name: id.into(), task: task.into(), backend: backend.into(),
        arch: arch.into(), languages: vec![], dir_path: ".".into(), weights_ready: true,
        sha256_verified: None, total_bytes: 1, files: vec![ModelFileManifest { role: "weights".into(), path: id.into(), sha256: None }],
        input: None, defaults: None, has_secret: None, error: None,
    };
    vec![
        mk("d", "detector", "ort", "rfdetr_seg"),
        mk("o", "ocr", "ort", "hayai_v2_7"),
        mk("i", "inpaint", "candle", "lama_fourier"),
    ]
}

#[test]
fn test_fa_p1_08_lock_mask_5px_and_p2_07_single_re_inpaint_on_blank_cache() {
    let (root, paths, db) = tmp_fa("p108");
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(40, 40, Rgb([200, 200, 200])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // P2-07: 无底图多框页面首次单框重擦必须成功且不触发“含锁定框拒绝对原图覆盖”
    let b1 = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.1, bbox_y: 0.2, bbox_w: 0.25, bbox_h: 0.5,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: Some("A".into()), translated_text: Some("甲".into()),
    }).unwrap();
    let b2 = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.4, bbox_y: 0.2, bbox_w: 0.3, bbox_h: 0.5,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: Some("B".into()), translated_text: Some("乙".into()),
    }).unwrap();
    let reg = mock_reg_3();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(None, None, None, None, Some("i"), Some(Arc::new(Fill250Inp)));
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(re_inpaint_single_region(&db, &hub, &reg, &b2.id, None)).unwrap();
    let clean_path = paths.clean_cache_dir.join(&book.id).join(format!("{}.png", page.id));
    assert!(clean_path.is_file());

    // P1-08: b1 锁定且写入底图特征色 [77,88,99] 后，重擦 b2 不得改写 b1 5px 邻域
    update_region(&db, UpdateRegionInput {
        id: b1.id.clone(), bbox_x: b1.bbox_x, bbox_y: b1.bbox_y, bbox_w: b1.bbox_w, bbox_h: b1.bbox_h,
        in_bubble: true, is_sfx: false, source_text: "A".into(), translated_text: "甲".into(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: true, region_locked: false, manual_edited: true,
    }).unwrap();
    RgbImage::from_pixel(40, 40, Rgb([77, 88, 99])).save(&clean_path).unwrap();
    rt.block_on(re_inpaint_single_region(&db, &hub, &reg, &b2.id, None)).unwrap();
    assert_ne!(list_pages(&db, &book.id).unwrap()[0].inpaint_status, "done");
    let after_img = image::open(&clean_path).unwrap().to_rgb8();
    assert_eq!(after_img.get_pixel(15, 16).0, [77, 88, 99]);
    assert_eq!(after_img.get_pixel(24, 16).0, [250, 250, 250]);

    // P2-07: 移动带 polygon_json 的检测框后 polygon_json 必须置空
    let det = replace_unlocked_regions(&db, page.id, vec![DetectedRegionInsert {
        sort_order: 9, panel_index: None, bbox_x: 0.05, bbox_y: 0.05, bbox_w: 0.1, bbox_h: 0.1,
        polygon_json: Some("[[0.05,0.05],[0.15,0.05],[0.15,0.15]]".into()), in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let poly_reg = det.iter().find(|r| r.polygon_json.is_some()).unwrap();
    let moved = update_region(&db, UpdateRegionInput {
        id: poly_reg.id.clone(), bbox_x: 0.55, bbox_y: poly_reg.bbox_y, bbox_w: poly_reg.bbox_w, bbox_h: poly_reg.bbox_h,
        in_bubble: true, is_sfx: false, source_text: String::new(), translated_text: String::new(),
        font_family: None, font_size: Some(33.0), writing_mode: "horizontal".into(), text_color: "#123456".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false,
    }).unwrap();
    assert!(moved.polygon_json.is_none());
}

#[test]
fn test_fa_p1_06_partial_ocr_and_p1_07_missing_trans_retry_and_p2_09_10() {
    let (root, paths, db) = tmp_fa("p106");
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(40, 40, Rgb([100, 110, 120])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // P2-09 & P2-10
    assert!(validate_setting_key("model.active.upscale").is_ok());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ul = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let uaddr = ul.local_addr().unwrap();
    let one_x = png_bytes(4, 4, [1, 2, 3]);
    rt.spawn(async move {
        if let Ok((mut s, _)) = ul.accept().await {
            let mut b = [0u8; 4096];
            let _ = s.read(&mut b).await;
            let hdr = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", one_x.len());
            let _ = s.write_all(hdr.as_bytes()).await;
            let _ = s.write_all(&one_x).await;
        }
    });
    let up = HttpUpscalePlugin::from_plugin(&ModelPluginInfo {
        id: "up".into(), name: "up".into(), task: "upscale".into(), backend: "http_plugin".into(),
        arch: "http".into(), languages: vec![], dir_path: ".".into(), weights_ready: true,
        sha256_verified: None, total_bytes: 0, files: vec![], input: None,
        defaults: Some(serde_json::json!({"endpoint": format!("http://{uaddr}/u"), "scale": 4})), has_secret: None, error: None,
    }).unwrap();
    let cur_rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    assert!(cur_rt.block_on(async { up.upscale(&ImageBuffer { width: 4, height: 4, rgb: vec![0; 48] }, 4) }).unwrap_err().to_string().contains("倍率"));

    // P1-06 + P1-07 联合验证：第 1 次 2 框中 1 框 OCR 失败；手工空框预设红色横排字体，补 OCR 保留其样式且失败框原像素不被擦除
    struct TwoDet;
    impl DetectorEngine for TwoDet {
        fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
            Ok(vec![
                DetectedRegion { bbox: [0.05, 0.05, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
                DetectedRegion { bbox: [0.55, 0.55, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9 },
            ])
        }
    }
    struct PartialFailOcr;
    impl OcrEngine for PartialFailOcr {
        fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> { Ok(vec!["OK".into(); crops.len()]) }
        fn recognize_batch_checked(&self, _: &[ImageBuffer], _: &str) -> AppResult<Vec<Result<String, String>>> {
            Ok(vec![Ok("你好".into()), Ok("  ".into())])
        }
    }
    let llm_l = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let la = llm_l.local_addr().unwrap();
    rt.spawn(async move {
        if let Ok((mut s, _)) = llm_l.accept().await {
            let mut b = [0u8; 4096];
            let _ = s.read(&mut b).await;
            let body = serde_json::json!({"choices":[{"message":{"content":r#"{"0":"世界"}"#}}]}).to_string();
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            let _ = s.write_all(resp.as_bytes()).await;
        }
    });
    let reg = mock_reg_3();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(TwoDet)), Some("o"), Some(Arc::new(PartialFailOcr)), Some("i"), Some(Arc::new(Fill250Inp)));
    let llm_cfg = LlmEndpointConfig { base_url: format!("http://{la}/v1"), model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let cli = reqwest::Client::new();
    let pcfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &cli, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm_cfg, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None, retry_only_failed_branch: false, only_branch: None, active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i") };
    assert!(rt.block_on(run_single_page(&db, &page, &[], &pcfg)).is_err());
    let c3 = image::open(paths.clean_cache_dir.join(&book.id).join(format!("{}.png", page.id))).unwrap().to_rgb8();
    assert_eq!(c3.get_pixel(28, 28).0, [100, 110, 120]);
    let p_after = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(p_after.error_stage.as_deref(), Some("ocr"));
    let before = crate::db::repo_regions::list_page_regions(&db, &page.id).unwrap();
    assert!(before[1].style_json.contains("ocr_failed"));
    assert!(rt.block_on(re_inpaint_single_region(&db, &hub, &reg, &before[1].id, None)).is_err());
    struct Retry;
    impl OcrEngine for Retry {
        fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
            assert_eq!(crops.len(), 1);
            Ok(vec!["补识别".into()])
        }
    }
    // 禁用检测并让翻译端点关闭，检验补识别范围和已成功译文是否保留。
    hub.seed_mock_engines(None, None, Some("o"), Some(Arc::new(Retry)), Some("i"), Some(Arc::new(Fill250Inp)));
    let retry = PageRunConfig { retry_only_failed_branch: true, ..pcfg };
    assert!(rt.block_on(run_single_page(&db, &p_after, &[], &retry)).is_err());
    let after = crate::db::repo_regions::list_page_regions(&db, &page.id).unwrap();
    assert_eq!(before[0].id, after[0].id);
    assert_eq!(after[0].translated_text, "世界");
    assert_eq!(after[1].source_text, "补识别");
    assert!(!after[1].style_json.contains("ocr_failed"));
}
