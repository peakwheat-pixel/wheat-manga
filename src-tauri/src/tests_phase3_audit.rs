use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use image::RgbImage;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::ai::engine_hub::EngineHub;
use crate::ai::glossary::filter_confirmed_glossary;
use crate::ai::registry::{ModelFileManifest, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::PromptTemplateItem;
use crate::db::models_workbench::{CreateIssueMarkerInput, CreateRegionInput, UpdateRegionInput};
use crate::db::paths::AppPaths;
use crate::db::repo_books::list_pages;
use crate::db::repo_glossary::{confirm_book_auto_glossary, list_glossary_terms, upsert_glossary_term};
use crate::db::repo_issues::create_issue_marker;
use crate::db::repo_regions::get_region;
use crate::db::repo_workbench::{create_region, sync_page_regions_snapshot, update_region};
use crate::db::models_pipeline::SaveGlossaryInput;
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig};

fn tmp_p3a(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("nmv2-p3a-{name}-{}", Uuid::new_v4()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn spawn_mock_llm(rt: &tokio::runtime::Runtime, reply_json: String) -> String {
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

struct EmptyDet;
impl DetectorEngine for EmptyDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> { Ok(vec![]) }
}
struct MockOcr(&'static str);
impl OcrEngine for MockOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        Ok(vec![self.0.to_string(); crops.len()])
    }
}
struct PassthroughInp;
impl InpaintEngine for PassthroughInp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(rgb.clone()) }
}

#[test]
fn test_phase3_audit_p1_snapshot_guards_cross_page_issue_and_auto_glossary() {
    let root = tmp_p3a("p1");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(64, 64, image::Rgb([240, 240, 240])).save(src.join("01.png")).unwrap();
    RgbImage::from_pixel(64, 64, image::Rgb([240, 240, 240])).save(src.join("02.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();

    // P1-01: 过期 expected_page_updated_at 必须拒绝回滚；且快照不得删除锁定气泡
    let r = create_region(&db, CreateRegionInput {
        page_id: pages[0].id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: Some("A".into()), translated_text: Some("甲".into()),
    }).unwrap();
    update_region(&db, UpdateRegionInput {
        id: r.id.clone(), bbox_x: r.bbox_x, bbox_y: r.bbox_y, bbox_w: r.bbox_w, bbox_h: r.bbox_h,
        in_bubble: true, is_sfx: false, source_text: "A".into(), translated_text: "甲".into(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25, letter_spacing: 0.0,
        text_align: "center".into(), inpaint_mode: "lama".into(), translation_locked: true, inpaint_locked: false,
        region_locked: false, manual_edited: true,
    }).unwrap();
    assert!(sync_page_regions_snapshot(&db, pages[0].id.clone(), "stale-ts".into(), vec![r]).is_err());
    assert!(sync_page_regions_snapshot(&db, pages[0].id.clone(), pages[0].updated_at.clone(), vec![]).is_err());

    // P2-16: 跨页 region_id 挂载 issue_marker 必须报错
    let r_p2 = create_region(&db, CreateRegionInput {
        page_id: pages[1].id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: None, translated_text: None,
    }).unwrap();
    assert!(create_issue_marker(&db, CreateIssueMarkerInput {
        book_id: book.id.clone(), page_id: pages[0].id.clone(), region_id: Some(r_p2.id),
        pos_x: None, pos_y: None, kind: "translation".into(), note: "错页".into(),
    }).is_err());

    // N-P2-10 残余：无空格 `auto:` 备注在全部确认后也应被剥离并视为已确认
    upsert_glossary_term(&db, SaveGlossaryInput {
        id: None, book_id: Some(book.id.clone()), source_term: "黒崎".into(), target_term: "黑崎".into(),
        is_do_not_translate: false, note: Some("auto:人名".into()),
    }).unwrap();
    assert_eq!(confirm_book_auto_glossary(&db, book.id.clone()).unwrap(), 1);
    let terms = list_glossary_terms(&db, Some(&book.id)).unwrap();
    assert_eq!(filter_confirmed_glossary(&terms).len(), 1);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_phase3_audit_p1_02_manual_blank_region_gets_ocr_and_translated() {
    let root = tmp_p3a("p102");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src = root.join("manga");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(120, 120, image::Rgb([245, 245, 245])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // 框1：手动划框新建（空原文/空译文，manual_edited=1）
    let r_blank = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(), source_text: None, translated_text: None,
    }).unwrap();
    // 框2：已有手工精修原文与译文（manual_edited=1），必须继续受保护不被覆写
    let r_edited = create_region(&db, CreateRegionInput {
        page_id: page.id.clone(), bbox_x: 0.5, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
        source_text: Some("手打原文".into()), translated_text: Some("手工精修译文".into()),
    }).unwrap();

    let mk = |sub: &str, id: &str, arch: &str, fname: &str| {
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
    let reg = vec![
        mk("detector", "mock-det", "rfdetr_seg", "d.onnx"),
        mk("ocr", "mock-ocr", "hayai_v2_7", "o.onnx"),
        mk("inpaint", "mock-inp", "lama_fourier", "l.safetensors"),
    ];
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("mock-det"), Some(Arc::new(EmptyDet)), Some("mock-ocr"), Some(Arc::new(MockOcr("ありがとう"))), Some("mock-inp"), Some(Arc::new(PassthroughInp)));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let base_url = spawn_mock_llm(&rt, r#"{"0":"谢谢"}"#.into());
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let client = reqwest::Client::new();
    let cfg = PageRunConfig { book: &book, registry: &reg, hub: &hub, client: &client, translation: crate::pipeline::page_runner::TranslationSource::Resolved(&llm, &tpl), glossary: &[], strategy: InpaintStrategy::Lama, retry_only_failed_branch: false, only_branch: None, active_detector: Some("mock-det"), active_ocr: Some("mock-ocr"), active_inpaint: Some("mock-inp") };
    rt.block_on(run_single_page(&db, &page, &[], &cfg)).unwrap();

    let blank_after = get_region(&db, &r_blank.id).unwrap().unwrap();
    assert_eq!((blank_after.source_text.as_str(), blank_after.translated_text.as_str()), ("ありがとう", "谢谢"));
    let edited_after = get_region(&db, &r_edited.id).unwrap().unwrap();
    assert_eq!((edited_after.source_text.as_str(), edited_after.translated_text.as_str()), ("手打原文", "手工精修译文"));
    let _ = fs::remove_dir_all(root);
}
