use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::PromptTemplateItem;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{list_page_regions, replace_unlocked_regions, update_page_inpaint_done, DetectedRegionInsert};
use crate::error::{AppError, AppResult};
use crate::media::importer::import_folder;
use crate::pipeline::orchestrator::BookPipelineParams;
use crate::pipeline::page_runner::TranslationSource;
use crate::pipeline::staggered::run_staggered_core;
use crate::tests_final_audit::tmp_fa;

struct SeqDet;
impl DetectorEngine for SeqDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok(vec![DetectedRegion {
            bbox: [0.1, 0.1, 0.3, 0.3], polygon: None, mask_rle: None, panel_index: None,
            in_bubble: true, is_sfx: false, confidence: 0.9,
        }])
    }
}

struct FailSecondOcr(AtomicUsize);
impl OcrEngine for FailSecondOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        let idx = self.0.fetch_add(1, Ordering::SeqCst);
        if idx == 1 {
            return Err(AppError::Validation("模拟 OCR 失败".into()));
        }
        Ok(vec![format!("原文{idx}"); crops.len()])
    }
}

struct OkInp;
impl InpaintEngine for OkInp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(rgb.clone()) }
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
        id: "t".into(), name: "t".into(), category: "ja_casual".into(),
        system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new(),
    }
}

async fn read_req(sock: &mut tokio::net::TcpStream) -> (String, String) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 { break; }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if buf.len() >= pos + 4 + len {
                return (head.lines().next().unwrap_or("").to_string(), String::from_utf8_lossy(&buf[pos + 4..pos + 4 + len]).into_owned());
            }
        }
    }
    (String::new(), String::new())
}

fn spawn_staggered_server(
    rt: &tokio::runtime::Runtime,
    hub: &Arc<EngineHub>,
) -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<bool>>>, Arc<Mutex<Vec<String>>>) {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let unload_cnt = Arc::new(AtomicUsize::new(0));
    let slots_at_chat = Arc::new(Mutex::new(Vec::new()));
    let chat_bodies = Arc::new(Mutex::new(Vec::new()));
    let (u_c, s_c, b_c, h_c) = (unload_cnt.clone(), slots_at_chat.clone(), chat_bodies.clone(), hub.clone());
    rt.spawn(async move {
        while let Ok((mut sock, _)) = lis.accept().await {
            let (line, body) = read_req(&mut sock).await;
            if line.contains("/v1/unload") {
                u_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
            } else {
                s_c.lock().unwrap().push(h_c.has_loaded_slots());
                b_c.lock().unwrap().push(body);
                let resp_body = r#"{"choices":[{"message":{"content":"{\"0\":\"译文\"}"}}]}"#;
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp_body.len(), resp_body);
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        }
    });
    (format!("http://{addr}/v1"), unload_cnt, slots_at_chat, chat_bodies)
}

fn setup_two_page_book(tag: &str, count: usize) -> (crate::tests::TempDirGuard, Arc<crate::db::DbManager>, String) {
    let (root, _paths, db) = tmp_fa(tag);
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 1..=count {
        RgbImage::from_pixel(60, 60, Rgb([180, 180, 180])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    (root, db, book.id)
}

/// 验证 Step 0 卸载探测、Step 1 全量视觉完成后 release_all() 再进 Step 3 滑动窗口纯翻译
#[test]
fn test_staggered_releases_vram_between_visual_and_translate() {
    let (_root, db, bid) = setup_two_page_book("stag-rel", 2);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(SeqDet)), Some("o"), Some(Arc::new(FailSecondOcr(AtomicUsize::new(10)))), Some("i"), Some(Arc::new(OkInp)));
    let (base_url, unload_cnt, slots_at_chat, chat_bodies) = spawn_staggered_server(&rt, &hub);
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let t = tpl();
    let mut events = Vec::new();
    let summary = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &bid, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)),
        |ev| events.push(ev),
    )).unwrap();

    assert_eq!((summary.succeeded, summary.failed, summary.canceled), (2, 0, false));
    assert_eq!(unload_cnt.load(Ordering::SeqCst), 1, "默认不立即卸载，仅应在视觉前卸载 1 次（保持 5 分钟驻留）");
    assert_eq!(slots_at_chat.lock().unwrap().as_slice(), &[false, false], "翻译阶段前必须已释放所有视觉显存槽位");
    assert!(chat_bodies.lock().unwrap()[1].contains("前文滑动窗口上下文"), "第 2 页应携带第 1 页滑动窗口上下文");
    let first_tr = events.iter().position(|e| e.stage == "translate").unwrap();
    let last_vis = events.iter().rposition(|e| e.stage == "visual").unwrap();
    assert!(last_vis < first_tr, "所有 visual 阶段事件必须早于首个 translate 事件");
    assert!(list_pages(&db, &bid).unwrap().iter().all(|p| p.status == "done"));
}

/// 验证阶段 1 失败页不会进入阶段 3 翻译，且 done && clean_file_missing 仅补擦不覆盖译文
#[test]
fn test_staggered_skips_visual_failed_and_preserves_missing_clean_done_translation() {
    let (_root, db, bid) = setup_two_page_book("stag-fail", 2);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(SeqDet)), Some("o"), Some(Arc::new(FailSecondOcr(AtomicUsize::new(0)))), Some("i"), Some(Arc::new(OkInp)));
    let (base_url, _, _, chat_bodies) = spawn_staggered_server(&rt, &hub);
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let t = tpl();

    let res = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &bid, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();
    assert_eq!((res.succeeded, res.failed), (1, 1));
    assert_eq!(chat_bodies.lock().unwrap().len(), 1, "阶段 1 失败页不得进入阶段 3 翻译");

    // 测试 done && clean_file_missing：第 1 页置 done 且删掉 clean 缓存，第 2 页设 done 且保留 clean 缓存
    let (_r2, db2, bid2) = setup_two_page_book("stag-clean", 2);
    let ps = list_pages(&db2, &bid2).unwrap();
    let r0 = replace_unlocked_regions(&db2, ps[0].id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    db2.write({
        let (id0, p0, p1) = (r0[0].id.clone(), ps[0].id.clone(), ps[1].id.clone());
        move |c| {
            c.execute("UPDATE regions SET source_text='原', translated_text='既有精修译文' WHERE id=?1", [id0])?;
            c.execute("UPDATE pages SET status='done', translate_status='done', inpaint_status='done', clean_image_path='cache/clean/missing/nope.png' WHERE id=?1", [p0])?;
            c.execute("UPDATE pages SET status='done', translate_status='done', inpaint_status='done' WHERE id=?1", [p1])?;
            Ok(())
        }
    }).unwrap();
    let clean1 = db2.paths().clean_cache_dir.join(&bid2).join(format!("{}.png", ps[1].id));
    fs::create_dir_all(clean1.parent().unwrap()).unwrap();
    RgbImage::from_pixel(60, 60, Rgb([250, 250, 250])).save(&clean1).unwrap();
    update_page_inpaint_done(&db2, ps[1].id.clone(), format!("cache/clean/{bid2}/{}.png", ps[1].id)).unwrap();
    db2.write({ let p1 = ps[1].id.clone(); move |c| { c.execute("UPDATE pages SET status='done', translate_status='done', inpaint_status='done' WHERE id=?1", [p1])?; Ok(()) } }).unwrap();

    chat_bodies.lock().unwrap().clear();
    let hub2 = Arc::new(EngineHub::new());
    hub2.seed_mock_engines(None, None, None, None, Some("i"), Some(Arc::new(OkInp)));
    let res2 = rt.block_on(run_staggered_core(
        &db2, &hub2, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &bid2, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();
    assert_eq!((res2.succeeded, res2.skipped), (1, 1));
    assert_eq!(chat_bodies.lock().unwrap().len(), 0, "done && clean_file_missing 仅补擦不入翻");
    assert_eq!(list_page_regions(&db2, &ps[0].id).unwrap()[0].translated_text, "既有精修译文");
    assert!(!list_pages(&db2, &bid2).unwrap()[0].clean_file_missing, "补擦后底图缓存应已生成");
}

/// 验证 page_indices 过滤与中途 cancel_flag 安全中止
#[test]
fn test_staggered_page_indices_filter_and_cancel_abort() {
    let (_root, db, bid) = setup_two_page_book("stag-idx", 2);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(Some("d"), Some(Arc::new(SeqDet)), Some("o"), Some(Arc::new(FailSecondOcr(AtomicUsize::new(10)))), Some("i"), Some(Arc::new(OkInp)));
    let (base_url, _, _, chat_bodies) = spawn_staggered_server(&rt, &hub);
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let t = tpl();

    let res = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &bid, only_page_id: None, page_indices: Some(&[1]), retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();
    assert_eq!((res.total_pages, res.succeeded), (1, 1));
    let pages_after = list_pages(&db, &bid).unwrap();
    assert_eq!((pages_after[0].status.as_str(), pages_after[1].status.as_str()), ("pending", "done"));

    chat_bodies.lock().unwrap().clear();
    hub.seed_mock_engines(Some("d"), Some(Arc::new(SeqDet)), Some("o"), Some(Arc::new(FailSecondOcr(AtomicUsize::new(10)))), Some("i"), Some(Arc::new(OkInp)));
    let cancel = Arc::new(AtomicBool::new(false));
    let c_clone = cancel.clone();
    let res_cancel = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &cancel,
        BookPipelineParams { book_id: &bid, only_page_id: None, page_indices: Some(&[0]), retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)),
        move |ev| if ev.stage == "visual" { c_clone.store(true, Ordering::SeqCst); },
    )).unwrap();
    assert!(res_cancel.canceled);
    assert_eq!(chat_bodies.lock().unwrap().len(), 0, "取消后不得进入阶段 3 翻译");
}

/// 验证翻译阶段中断后重跑错峰：已擦净的 inpainted 页直接进 Step 3 补译，不误卸本地 LLM 也不重跑视觉
#[test]
fn test_staggered_resumes_inpainted_page_without_unload_or_visual() {
    let (_root, db, bid) = setup_two_page_book("stag-resume", 1);
    let page = list_pages(&db, &bid).unwrap().pop().unwrap();
    let reg = replace_unlocked_regions(&db, page.id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let clean_path = db.paths().clean_cache_dir.join(&bid).join(format!("{}.png", page.id));
    fs::create_dir_all(clean_path.parent().unwrap()).unwrap();
    RgbImage::from_pixel(60, 60, Rgb([240, 240, 240])).save(&clean_path).unwrap();
    update_page_inpaint_done(&db, page.id.clone(), format!("cache/clean/{bid}/{}.png", page.id)).unwrap();
    db.write({
        let (rid, pid) = (reg[0].id.clone(), page.id.clone());
        move |c| {
            c.execute("UPDATE regions SET source_text='おはよう' WHERE id=?1", [rid])?;
            c.execute("UPDATE pages SET status='inpainted', translate_status='pending', inpaint_status='done' WHERE id=?1", [pid])?;
            Ok(())
        }
    }).unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    // 刻意不往 hub 注入任何视觉模型：若错峰误触发视觉阶段会因找不到权重报错
    let hub = Arc::new(EngineHub::new());
    let (base_url, unload_cnt, _, chat_bodies) = spawn_staggered_server(&rt, &hub);
    let llm = LlmEndpointConfig { base_url, model: "m".into(), api_key: None, vlm_enabled: false, disable_thinking: false, review_translation: false, timeout_secs: 15 };
    let t = tpl();
    crate::db::repo_settings::set_setting(&db, "vram.auto_unload_llm_on_book_done".into(), serde_json::json!(false)).unwrap();
    let res = rt.block_on(run_staggered_core(
        &db, &hub, &mock_reg(), &Arc::new(AtomicBool::new(false)),
        BookPipelineParams { book_id: &bid, only_page_id: None, page_indices: None, retry_failed_only: false, only_branch: None, staggered: true, template_id: None, provider_id: None },
        Some(TranslationSource::Resolved(&llm, &t)), |_| {},
    )).unwrap();

    assert_eq!((res.succeeded, res.failed), (1, 0));
    assert_eq!(unload_cnt.load(Ordering::SeqCst), 0, "关闭整卷完成自动卸载时，纯补译续跑不应卸载本地 LLM");
    assert_eq!(chat_bodies.lock().unwrap().len(), 1);
    assert_eq!(list_pages(&db, &bid).unwrap()[0].status, "done");
}
