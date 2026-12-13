//! 流水线测试的共享夹具：本地可编程 mock 服务器、建书与页状态构造。
//! 供 `g4_pipeline.rs` 使用；后续各组需要跑流水线 + mock LLM 时也从这里取，避免复制。

use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, MaskBuffer, OcrEngine};
use crate::ai::translate::LlmEndpointConfig;
use crate::db::models::{PageItem, PromptTemplateItem};
use crate::db::models_pipeline::PipelineRunSummary;
use crate::db::repo_books::list_pages;
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::orchestrator::BookPipelineParams;
use crate::pipeline::page_runner::TranslationSource;
use crate::pipeline::staggered::run_staggered_core;
use crate::tests_final_audit::tmp_fa;

pub(super) struct OkInp;
impl InpaintEngine for OkInp {
    fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(rgb.clone()) }
}

pub(super) fn mock_reg() -> Vec<ModelPluginInfo> {
    let mk = |id: &str, task: &str, backend: &str, arch: &str| ModelPluginInfo {
        id: id.into(), name: id.into(), task: task.into(), backend: backend.into(), arch: arch.into(),
        languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: Some(true),
        total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None,
    };
    vec![mk("d", "detector", "ort", "rfdetr_seg"), mk("o", "ocr", "ort", "hayai_v2_7"), mk("i", "inpaint", "candle", "lama")]
}

pub(super) fn tpl() -> PromptTemplateItem {
    PromptTemplateItem {
        id: "t".into(), name: "t".into(), category: "ja_casual".into(),
        system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new(),
    }
}

pub(super) fn llm(base_url: String) -> LlmEndpointConfig {
    LlmEndpointConfig { base_url, model: "m".into(), api_key: None, mode: Default::default(), provider_id: None, disable_thinking: false, timeout_secs: 15 }
}

/// 单气泡翻译请求的成功响应
pub(super) const TRANSLATED: &str = r#"{"choices":[{"message":{"content":"{\"0\":\"译文\"}"}}]}"#;
pub(super) const GLOSSARY_PROMPT_MARK: &str = "从漫画对白中提取";
pub(super) const TRANSLATE_PROMPT_MARK: &str = "本页待翻译气泡";

/// 一页书，插入 `lines.length` 个带原文的框；返回 (临时目录, 库, 书 id, 页 id)。临时目录必须保活到测试结束
pub(super) fn setup_book(tag: &str, lines: &[&str]) -> (crate::tests::TempDirGuard, Arc<DbManager>, String, String) {
    let (root, _paths, db) = tmp_fa(tag);
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    RgbImage::from_pixel(60, 60, Rgb([180, 180, 180])).save(dir.join("01.png")).unwrap();
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let inserts: Vec<DetectedRegionInsert> = lines.iter().enumerate().map(|(i, _)| DetectedRegionInsert {
        sort_order: i as i64, panel_index: None, bbox_x: 0.1, bbox_y: 0.05 + 0.1 * i as f64, bbox_w: 0.3, bbox_h: 0.08,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "horizontal".into(),
    }).collect();
    let ids: Vec<String> = replace_unlocked_regions(&db, page.id.clone(), inserts).unwrap().into_iter().map(|r| r.id).collect();
    let texts: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    db.write(move |c| {
        for (id, text) in ids.iter().zip(texts.iter()) {
            c.execute("UPDATE regions SET source_text = ?1 WHERE id = ?2", [text, id])?;
        }
        Ok(())
    }).unwrap();
    (root, db, book.id, page.id)
}

/// 把这一页置为「擦除已完成、译文未完成」：整卷错峰流水线会跳过视觉阶段，直接进入大模型翻译
pub(super) fn mark_translate_resume(db: &DbManager, book_id: &str, page_id: &str) {
    let clean = db.paths().clean_cache_dir.join(book_id).join(format!("{page_id}.png"));
    fs::create_dir_all(clean.parent().unwrap()).unwrap();
    RgbImage::from_pixel(60, 60, Rgb([240, 240, 240])).save(&clean).unwrap();
    let rel = format!("cache/clean/{book_id}/{page_id}.png");
    db.write({
        let pid = page_id.to_string();
        move |c| {
            c.execute(
                "UPDATE pages SET status = 'inpainted', translate_status = 'pending', inpaint_status = 'done', clean_image_path = ?2 WHERE id = ?1",
                rusqlite::params![pid, rel],
            )?;
            Ok(())
        }
    }).unwrap();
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

/// 决定 mock 对第 idx 个请求的响应：(状态码, Retry-After 秒数, 正文, 延迟毫秒)
pub(super) type Responder = Arc<dyn Fn(usize, &str) -> (u16, Option<u64>, String, u64) + Send + Sync>;

/// 可编程的本地 mock：`/v1/unload` 立即返回 200；其余请求按到达序号交给 responder。返回 base_url 与各请求的正文
pub(super) fn spawn_mock(rt: &tokio::runtime::Runtime, responder: Responder) -> (String, Arc<Mutex<Vec<String>>>) {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (req_log, respond) = (requests.clone(), responder);
    rt.spawn(async move {
        while let Ok((mut sock, _)) = lis.accept().await {
            let (req_log, respond) = (req_log.clone(), respond.clone());
            tokio::spawn(async move {
                let (line, body) = read_req(&mut sock).await;
                if line.contains("/v1/unload") {
                    let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
                    return;
                }
                let idx = {
                    let mut log = req_log.lock().unwrap_or_else(|e| e.into_inner());
                    let idx = log.len();
                    log.push(body.clone());
                    idx
                };
                let (status, retry_after, resp_body, delay_ms) = respond(idx, &body);
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                let mut head = format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n");
                if let Some(secs) = retry_after {
                    head.push_str(&format!("Retry-After: {secs}\r\n"));
                }
                head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", resp_body.len()));
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(resp_body.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/v1"), requests)
}

/// 整卷错峰跑一遍，返回 (汇总, 耗时毫秒)
pub(super) fn run_staggered(
    rt: &tokio::runtime::Runtime,
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    cancel: &Arc<AtomicBool>,
    book_id: &str,
    llm_cfg: &LlmEndpointConfig,
) -> (PipelineRunSummary, u128) {
    let started = Instant::now();
    let (registry, template) = (mock_reg(), tpl());
    let task = run_staggered_core(
        db, hub, &registry, cancel,
        BookPipelineParams {
            book_id, only_page_id: None, page_indices: None, retry_failed_only: false,
            only_branch: None, staggered: true, template_id: None, provider_id: None,
        },
        Some(TranslationSource::Resolved(llm_cfg, &template)),
        |_| {},
    );
    let bytes = std::mem::size_of_val(&task);
    assert!(bytes < 64 * 1024, "错峰任务栈占用过大：{bytes} bytes");
    let summary = rt.block_on(task).unwrap();
    (summary, started.elapsed().as_millis())
}

/// 每个框都识别成同一句话的 OCR
pub(super) struct FixedOcr(pub &'static str);
impl OcrEngine for FixedOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], _: &str) -> AppResult<Vec<String>> {
        Ok(vec![self.0.to_string(); crops.len()])
    }
}

/// 检测结果与 `setup_book` 建的三个框位置相同：重跑视觉阶段时，页面上还是这三处文字
pub(super) struct SameThreeBoxes;
impl DetectorEngine for SameThreeBoxes {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> {
        Ok((0..3).map(|i| DetectedRegion {
            bbox: [0.1, 0.05 + 0.1 * i as f32, 0.3, 0.08], polygon: None, mask_rle: None, panel_index: None,
            in_bubble: true, is_sfx: false, confidence: 0.9,
        }).collect())
    }
}

pub(super) fn only_page(db: &DbManager, book_id: &str) -> PageItem {
    list_pages(db, book_id).unwrap().pop().unwrap()
}
