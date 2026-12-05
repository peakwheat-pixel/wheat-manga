//! 第七轮（发布前全仓审计 + 深度补充审计）反例固化：每条都是审计报告给出的可复现步骤

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::{BookSummary, PageItem, PromptTemplateItem};
use crate::db::repo_books::{list_books, list_pages};
use crate::db::repo_regions::list_page_regions;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig, TranslationSource};
use crate::tests_final_audit::tmp_fa;

pub(crate) const ORIGINAL: [u8; 3] = [90, 80, 70];
pub(crate) const ERASED: [u8; 3] = [250, 250, 250];

/// 两个互不相邻的气泡框
fn two_boxes() -> Vec<DetectedRegion> {
    [0.1, 0.55]
        .into_iter()
        .map(|x| DetectedRegion {
            bbox: [x, 0.2, 0.25, 0.5], polygon: None, mask_rle: None, panel_index: None, in_bubble: true, is_sfx: false, confidence: 0.9,
        })
        .collect()
}

/// 记录检测被调用的次数
struct CountingDet(Arc<AtomicUsize>);
impl DetectorEngine for CountingDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(two_boxes())
    }
}

struct PlainDet;
impl DetectorEngine for PlainDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok(two_boxes())
    }
}

/// 首次调用时第二个框返回空白字符串（成功值，不是错误）；之后全部正常
struct SecondBlankOnceOcr(Arc<AtomicUsize>);
impl OcrEngine for SecondBlankOnceOcr {
    fn recognize_batch(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        Ok(vec!["原文".to_string(); c.len()])
    }
    fn recognize_batch_checked(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<Result<String, String>>> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(vec![Ok("原文甲".into()), Ok("   ".into())])
        } else {
            Ok((0..c.len()).map(|i| Ok(format!("原文{i}"))).collect())
        }
    }
}

/// 擦除一律涂白，便于从像素判断哪些框被处理过
pub(crate) struct WhiteInp;
impl InpaintEngine for WhiteInp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
        Ok(ImageBuffer { width: rgb.width, height: rgb.height, rgb: vec![250; rgb.rgb.len()] })
    }
}

pub(crate) fn registry() -> Vec<crate::ai::registry::ModelPluginInfo> {
    use crate::ai::registry::{ModelFileManifest, ModelPluginInfo};
    [("d", "detector", "rfdetr_seg"), ("o", "ocr", "hayai_v2_7"), ("i", "inpaint", "lama")]
        .into_iter()
        .map(|(id, task, arch)| ModelPluginInfo {
            id: id.into(), name: id.into(), task: task.into(), backend: "candle".into(), arch: arch.into(),
            languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1,
            files: vec![ModelFileManifest { role: "weights".into(), path: id.into(), sha256: None }],
            input: None, defaults: None, has_secret: None, error: None,
        })
        .collect()
}

fn mock_translation_ok(rt: &tokio::runtime::Runtime) -> LlmEndpointConfig {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        while let Ok((mut s, _)) = lis.accept().await {
            let mut b = [0u8; 8192];
            let _ = s.read(&mut b).await;
            let body = r#"{"choices":[{"message":{"content":"{\"0\":\"你好\",\"1\":\"世界\"}"}}]}"#;
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await;
        }
    });
    LlmEndpointConfig { base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None, vlm_enabled: false, timeout_secs: 15 }
}

fn template() -> PromptTemplateItem {
    PromptTemplateItem {
        id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(),
        is_builtin: true, updated_at: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn config<'a>(
    book: &'a BookSummary, reg: &'a [crate::ai::registry::ModelPluginInfo], hub: &'a Arc<EngineHub>, cli: &'a reqwest::Client,
    llm: &'a LlmEndpointConfig, tpl: &'a PromptTemplateItem, retry_only: bool,
) -> PageRunConfig<'a> {
    PageRunConfig {
        book, registry: reg, hub, client: cli, translation: TranslationSource::Resolved(llm, tpl), glossary: &[],
        strategy: InpaintStrategy::Lama, retry_only_failed_branch: retry_only, only_branch: None,
        active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i"),
    }
}

pub(crate) fn page(db: &crate::db::DbManager, book_id: &str) -> PageItem {
    list_pages(db, book_id).unwrap().remove(0)
}

/// 底图上指定像素的颜色；底图尚未生成时返回原图颜色
pub(crate) fn clean_pixel(cache_dir: &Path, page: &PageItem, x: u32, y: u32) -> [u8; 3] {
    match image::open(cache_dir.join(&page.book_id).join(format!("{}.png", page.id))) {
        Ok(img) => img.to_rgb8().get_pixel(x, y).0,
        Err(_) => ORIGINAL,
    }
}

pub(crate) fn imported_book(root: &Path, db: &crate::db::DbManager) -> BookSummary {
    let dir = root.join("m");
    fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(40, 40, Rgb(ORIGINAL)).save(dir.join("01.png")).unwrap();
    import_folder(db, &dir, "ja".into(), "skip".into()).unwrap()
}

/// OCR 返回空白必须按失败处理：该框保留原像素并带 ocr_failed，整页为失败；
/// 随后「仅重跑失败页」不得重新检测、不得丢失已成功框的译文，补上译文后该框才被擦除
#[test]
fn test_r7_p1_h_blank_ocr_box_is_protected_and_retry_is_incremental() {
    let (root, paths, db) = tmp_fa("r7-blank-ocr");
    let book = imported_book(&root, &db);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (llm, tpl, cli, reg) = (mock_translation_ok(&rt), template(), reqwest::Client::new(), registry());
    let (detect_calls, hub) = (Arc::new(AtomicUsize::new(0)), Arc::new(EngineHub::new()));
    hub.seed_mock_engines(
        Some("d"), Some(Arc::new(CountingDet(detect_calls.clone()))), Some("o"),
        Some(Arc::new(SecondBlankOnceOcr(Arc::new(AtomicUsize::new(0))))), Some("i"), Some(Arc::new(WhiteInp)),
    );

    // 首轮：第二个框 OCR 空白
    let first = page(&db, &book.id);
    assert!(rt.block_on(run_single_page(&db, &first, &[], &config(&book, &reg, &hub, &cli, &llm, &tpl, false))).is_err(), "整页不应报告成功");
    let after = page(&db, &book.id);
    assert_eq!(after.status, "failed", "整页必须显示为失败，才能被「重跑失败页」选中");
    assert_eq!(after.error_stage.as_deref(), Some("ocr"));
    assert_eq!(list_books(&db).unwrap()[0].failed_count, 1);
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 16, 16), ERASED, "识别成功的框正常擦除");
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 26, 16), ORIGINAL, "空白 OCR 的框必须保留原像素");
    let regions = list_page_regions(&db, &after.id).unwrap();
    assert_eq!(regions[0].translated_text, "你好");
    assert!(!regions[0].style_json.contains("ocr_failed"), "识别成功的框不应带失败标记");
    assert!(regions[1].translated_text.trim().is_empty(), "空白框没有原文，不得产生译文");
    assert!(regions[1].style_json.contains("ocr_failed"), "空白框必须持久化 ocr_failed");

    // 仅重跑失败页：只补 OCR 失败的框
    rt.block_on(run_single_page(&db, &after, &[], &config(&book, &reg, &hub, &cli, &llm, &tpl, true))).expect("重试应成功");
    let retried = page(&db, &book.id);
    assert_eq!(detect_calls.load(Ordering::SeqCst), 1, "重试不得重新检测");
    assert_eq!(retried.status, "done");
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &retried, 16, 16), ERASED);
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &retried, 26, 16), ERASED, "补上译文后该框才被擦除");
    let regions = list_page_regions(&db, &retried.id).unwrap();
    assert_eq!(regions[0].translated_text, "你好", "已成功的译文必须保留");
    assert!(!regions[1].translated_text.trim().is_empty(), "空白框重试后应得到译文");
    assert!(regions.iter().all(|r| !r.style_json.contains("ocr_failed")));
    drop(hub);
    let _ = fs::remove_dir_all(root);
}

/// 所有框都返回空白时同样不得擦除任何像素，整页失败
#[test]
fn test_r7_p1_h_all_blank_ocr_erases_nothing() {
    struct AllBlank;
    impl OcrEngine for AllBlank {
        fn recognize_batch(&self, _: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
            Ok(vec![String::new()])
        }
        fn recognize_batch_checked(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<Result<String, String>>> {
            Ok(vec![Ok(String::new()); c.len()])
        }
    }
    let (root, paths, db) = tmp_fa("r7-all-blank");
    let book = imported_book(&root, &db);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (llm, tpl, cli, reg) = (mock_translation_ok(&rt), template(), reqwest::Client::new(), registry());
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(PlainDet)), Some("o"), Some(Arc::new(AllBlank)), Some("i"), Some(Arc::new(WhiteInp)));
    let first = page(&db, &book.id);
    assert!(rt.block_on(run_single_page(&db, &first, &[], &config(&book, &reg, &hub, &cli, &llm, &tpl, false))).is_err());
    let after = page(&db, &book.id);
    assert_eq!((after.status.as_str(), after.error_stage.as_deref()), ("failed", Some("ocr")));
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 16, 16), ORIGINAL);
    assert_eq!(clean_pixel(&paths.clean_cache_dir, &after, 26, 16), ORIGINAL);
    assert!(list_page_regions(&db, &after.id).unwrap().iter().all(|r| r.style_json.contains("ocr_failed")));
    drop(hub);
    let _ = fs::remove_dir_all(root);
}

/// 手工框「原文为空、已有译文」经 OCR 补上原文后不会再进入翻译，translation_pending 必须随之清除，
/// 否则会永久残留并让该页反复被「重试失败页」选中；译文仍为空的手工框照常等待翻译
#[test]
fn test_r7_manual_box_pending_flag_follows_translation_need() {
    use crate::db::models_workbench::CreateRegionInput;
    use crate::db::repo_regions::batch_update_region_ocr_color;
    struct PlainOcr;
    impl OcrEngine for PlainOcr {
        fn recognize_batch(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
            Ok(vec!["原文".to_string(); c.len()])
        }
        fn recognize_batch_checked(&self, c: &[ImageBuffer], _: &str) -> AppResult<Vec<Result<String, String>>> {
            Ok((0..c.len()).map(|_| Ok("原文".to_string())).collect())
        }
    }
    let manual = |db: &crate::db::DbManager, page_id: &str, x: f64, tr: &str| {
        crate::db::repo_workbench::create_region(db, CreateRegionInput {
            page_id: page_id.into(), bbox_x: x, bbox_y: 0.2, bbox_w: 0.25, bbox_h: 0.5, in_bubble: true, is_sfx: false,
            writing_mode: "vertical".into(), source_text: Some(String::new()), translated_text: Some(tr.into()),
        }).unwrap()
    };

    // SQL 层：标志的去留只取决于该框是否还需要翻译
    let (root, _, db) = tmp_fa("r7-pending-sql");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let (a, b) = (manual(&db, &p.id, 0.1, "手写译文"), manual(&db, &p.id, 0.55, ""));
    let (ia, ib) = (a.id.clone(), b.id.clone());
    db.write(move |c| {
        for id in [ia, ib] {
            c.execute("UPDATE regions SET style_json = ?1 WHERE id = ?2",
                rusqlite::params![r#"{"translation_pending":true,"ocr_failed":true}"#, id])?;
        }
        Ok(())
    }).unwrap();
    batch_update_region_ocr_color(&db, vec![
        (a.id, "甲".into(), "#000000".into(), None, None, 20.0, "vertical".into()),
        (b.id, "乙".into(), "#000000".into(), None, None, 20.0, "vertical".into()),
    ]).unwrap();
    let rows = list_page_regions(&db, &p.id).unwrap();
    assert!(!rows[0].style_json.contains("translation_pending") && !rows[0].style_json.contains("ocr_failed"), "已有译文的手工框不再翻译");
    assert!(rows[1].style_json.contains("translation_pending") && !rows[1].style_json.contains("ocr_failed"), "译文为空的手工框仍需翻译");

    // 流水线端到端：两个手工框与检测结果重合，OCR 补原文后只翻译文为空的那一个
    let (root2, _, db2) = tmp_fa("r7-pending-run");
    let book2 = imported_book(&root2, &db2);
    let p2 = page(&db2, &book2.id);
    manual(&db2, &p2.id, 0.1, "手写译文");
    manual(&db2, &p2.id, 0.55, "");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (llm, tpl, cli, reg) = (mock_translation_ok(&rt), template(), reqwest::Client::new(), registry());
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(PlainDet)), Some("o"), Some(Arc::new(PlainOcr)), Some("i"), Some(Arc::new(WhiteInp)));
    rt.block_on(run_single_page(&db2, &p2, &[], &config(&book2, &reg, &hub, &cli, &llm, &tpl, false))).expect("整页应成功");
    let rows = list_page_regions(&db2, &p2.id).unwrap();
    assert_eq!(rows[0].translated_text, "手写译文", "已有译文不被覆盖");
    assert_eq!(rows[1].translated_text, "你好", "译文为空的手工框照常翻译");
    assert!(rows.iter().all(|r| r.source_text == "原文" && !r.style_json.contains("pending") && !r.style_json.contains("ocr_failed")),
        "{:?}", rows.iter().map(|r| &r.style_json).collect::<Vec<_>>());
    assert_eq!(page(&db2, &book2.id).status, "done");
    drop(hub);
    let _ = fs::remove_dir_all(root);
    let _ = fs::remove_dir_all(root2);
}
