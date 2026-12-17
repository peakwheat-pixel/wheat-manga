//! 错峰模式阶段 1B：单次加载 OCR 引擎，支持跨页聚批（最多 16 页 / 128 框）并发解码 + 颜色采样 + 单事务落库。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::ai::color::analyze_region_style;
use crate::ai::traits::{ImageBuffer, OcrEngine};
use crate::db::models::PageItem;
use crate::db::models_pipeline::{PipelineProgressEvent, RegionItem};
use crate::db::repo_pipeline_commits::commit_ocr_color_stage;
use crate::db::repo_regions::mark_page_failed;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::image_prefetch::OrderedPrefetcher;
use crate::pipeline::mask_utils::{crop_region_rgb, decode_rgb_image};
use crate::pipeline::page_runner::PageRunConfig;
use crate::pipeline::retry;
use crate::pipeline::step_progress::{elapsed_ms_since, make_step_event};

const MACRO_BATCH_MAX_PAGES: usize = 16;
const MACRO_BATCH_MAX_CROPS: usize = 128;

pub(crate) struct OcrPageTask {
    pub page: PageItem,
    pub display_idx: usize,
    pub retry_only_failed: bool,
}

pub(crate) struct OcrPhaseOutcome {
    pub ready_for_inpaint: Vec<OcrPageTask>,
    pub partial_ocr_msgs: HashMap<String, String>,
    pub failed: usize,
    pub canceled: bool,
}

struct PreparedOcrPage {
    task: OcrPageTask,
    raw_rgb: Arc<ImageBuffer>,
    targets: Vec<RegionItem>,
    crops: Vec<ImageBuffer>,
}

fn prepare_ocr_page(db: &DbManager, task: OcrPageTask, sfx_skip: bool) -> Result<PreparedOcrPage, (OcrPageTask, AppError)> {
    let raw_rgb = match read_page_raw(db, &task.page.id).and_then(|p| decode_rgb_image(&p.bytes)) {
        Ok(img) => Arc::new(img),
        Err(e) => return Err((task, e)),
    };
    let saved_regions = match crate::db::repo_regions::list_page_regions(db, &task.page.id) {
        Ok(rs) => rs,
        Err(e) => return Err((task, e)),
    };
    let retry_ids = if task.retry_only_failed {
        let m = retry::marked(&saved_regions, "ocr_failed");
        (!m.is_empty()).then_some(m)
    } else {
        None
    };
    let targets: Vec<RegionItem> = saved_regions
        .iter()
        .filter(|r| {
            retry_ids.as_ref().is_none_or(|ids| ids.contains(&r.id))
                && !r.region_locked
                && !r.translation_locked
                && !(sfx_skip && r.is_sfx)
                && (!r.manual_edited || r.source_text.trim().is_empty())
        })
        .cloned()
        .collect();
    let crops = targets
        .iter()
        .map(|r| crop_region_rgb(&raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], 6))
        .collect();
    Ok(PreparedOcrPage { task, raw_rgb, targets, crops })
}

fn mark_ocr_failed(db: &DbManager, book_id: &str, task: &OcrPageTask, msg: &str) {
    crate::logging::log_error("staggered", "ocr", msg, serde_json::json!({ "book_id": book_id, "page_id": task.page.id, "page_index": task.page.page_index + 1 }));
    let _ = mark_page_failed(db, task.page.id.clone(), "ocr".into(), msg.to_string());
}

/// 执行阶段 1B：单次常驻 OCR 引擎处理全部待识别页
pub(crate) async fn run_ocr_phase<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>, cfg: &PageRunConfig<'_>, book_id: &str, total_pages: usize,
    tasks: Vec<OcrPageTask>, cancel_flag: &Arc<AtomicBool>, emit: &mut F,
) -> AppResult<OcrPhaseOutcome> {
    let mut outcome = OcrPhaseOutcome { ready_for_inpaint: Vec::new(), partial_ocr_msgs: HashMap::new(), failed: 0, canceled: false };
    if tasks.is_empty() || cancel_flag.load(Ordering::Relaxed) {
        outcome.canceled = cancel_flag.load(Ordering::Relaxed);
        return Ok(outcome);
    }
    let ocr: Arc<dyn OcrEngine> = match cfg.hub.get_ocr_with_pref(cfg.registry, cfg.active_ocr) {
        Ok(o) => o,
        Err(e) => {
            let msg = e.to_string();
            for task in &tasks {
                emit(make_step_event(book_id, "staggered", task.display_idx, total_pages, "ocr", "failed", Some(0), Some(&task.page.id), &msg));
                mark_ocr_failed(db, book_id, task, &msg);
                outcome.failed += 1;
            }
            return Ok(outcome);
        }
    };

    let cross_batch = ocr.supports_cross_page_batch();
    let sfx_skip = cfg.book.sfx_policy == "skip";
    let lang = cfg.book.language_hint.clone();
    let db_pf = Arc::clone(db);
    let mut prefetcher = OrderedPrefetcher::spawn(tasks, 2, 6, Arc::clone(cancel_flag), move |t| {
        prepare_ocr_page(&db_pf, t, sfx_skip)
    });

    let mut pending_batch: Vec<PreparedOcrPage> = Vec::new();
    let mut pending_crops: usize = 0;

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            outcome.canceled = true;
            break;
        }
        let next = prefetcher.next_item();
        let finished_stream = next.is_none();
        if let Some((_, item)) = next {
            match item {
                Err((task, err)) => {
                    let msg = err.to_string();
                    emit(make_step_event(book_id, "staggered", task.display_idx, total_pages, "ocr", "failed", Some(0), Some(&task.page.id), &msg));
                    mark_ocr_failed(db, book_id, &task, &msg);
                    outcome.failed += 1;
                }
                Ok(prep) => {
                    if prep.targets.is_empty() {
                        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "ocr", "skipped", Some(0), Some(&prep.task.page.id), "无待识别气泡"));
                        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "color", "skipped", Some(0), Some(&prep.task.page.id), "无待分析气泡"));
                        let db_c = Arc::clone(db);
                        let pid = prep.task.page.id.clone();
                        let _ = tokio::task::spawn_blocking(move || commit_ocr_color_stage(&db_c, pid, Vec::new(), Vec::new(), false)).await;
                        outcome.ready_for_inpaint.push(prep.task);
                    } else {
                        pending_crops += prep.crops.len();
                        pending_batch.push(prep);
                    }
                }
            }
        }

        let should_flush = !pending_batch.is_empty()
            && (finished_stream
                || !cross_batch
                || pending_batch.len() >= MACRO_BATCH_MAX_PAGES
                || pending_crops >= MACRO_BATCH_MAX_CROPS);

        if should_flush {
            let batch = std::mem::take(&mut pending_batch);
            pending_crops = 0;
            flush_ocr_batch(db, &ocr, &lang, book_id, total_pages, batch, &mut outcome, emit).await?;
        }

        if finished_stream {
            break;
        }
    }

    prefetcher.stop_and_join();
    if cancel_flag.load(Ordering::Relaxed) {
        outcome.canceled = true;
    }
    Ok(outcome)
}

async fn flush_ocr_batch<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>,
    ocr: &Arc<dyn OcrEngine>,
    lang: &str,
    book_id: &str,
    total_pages: usize,
    batch: Vec<PreparedOcrPage>,
    outcome: &mut OcrPhaseOutcome,
    emit: &mut F,
) -> AppResult<()> {
    let batch_started = Instant::now();
    let mut all_crops = Vec::new();
    let mut spans = Vec::with_capacity(batch.len());
    for prep in &batch {
        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "ocr", "started", None, Some(&prep.task.page.id), "文字识别"));
        let start = all_crops.len();
        all_crops.extend(prep.crops.iter().cloned());
        spans.push((start, all_crops.len()));
    }

    let ocr_c = Arc::clone(ocr);
    let lang_c = lang.to_string();
    let total_crops = all_crops.len();
    let batch_res = tokio::task::spawn_blocking(move || ocr_c.recognize_batch_checked(&all_crops, &lang_c))
        .await
        .map_err(|e| AppError::Channel(format!("OCR 任务异常退出: {e}")))?;

    let per_page_results: Vec<AppResult<Vec<Result<String, String>>>> = match batch_res {
        Ok(checked) if checked.len() == total_crops => spans
            .into_iter()
            .map(|(s, e)| Ok(checked[s..e].to_vec()))
            .collect(),
        Ok(_) => (0..batch.len()).map(|_| Err(AppError::Validation("OCR 返回框数不匹配".into()))).collect(),
        Err(e) if batch.len() == 1 => vec![Err(e)],
        Err(_) => {
            // 宏批次异常时按页回退隔离，防止单页异常连累整批
            let mut fallback = Vec::with_capacity(batch.len());
            for prep in &batch {
                let ocr_s = Arc::clone(ocr);
                let crops_s = prep.crops.clone();
                let lang_s = lang.to_string();
                let r = tokio::task::spawn_blocking(move || ocr_s.recognize_batch_checked(&crops_s, &lang_s))
                    .await
                    .map_err(|je| AppError::Channel(format!("OCR 任务异常退出: {je}")))?;
                fallback.push(r);
            }
            fallback
        }
    };

    let total_ocr_ms = elapsed_ms_since(batch_started);
    let batch_len = batch.len().max(1) as u64;
    let base_ms = total_ocr_ms / batch_len;
    let rem_ms = total_ocr_ms % batch_len;

    for (idx, (prep, res)) in batch.into_iter().zip(per_page_results.into_iter()).enumerate() {
        let ocr_ms = base_ms + u64::from((idx as u64) < rem_ms);
        let checked = match res {
            Ok(v) if v.len() == prep.targets.len() => v,
            Ok(_) => {
                let msg = "OCR 返回框数不匹配".to_string();
                emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "ocr", "failed", Some(ocr_ms), Some(&prep.task.page.id), &msg));
                mark_ocr_failed(db, book_id, &prep.task, &msg);
                outcome.failed += 1;
                continue;
            }
            Err(e) => {
                let msg = e.to_string();
                emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "ocr", "failed", Some(ocr_ms), Some(&prep.task.page.id), &msg));
                mark_ocr_failed(db, book_id, &prep.task, &msg);
                outcome.failed += 1;
                continue;
            }
        };
        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "ocr", "done", Some(ocr_ms), Some(&prep.task.page.id), "文字识别完成"));

        let color_started = Instant::now();
        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "color", "started", None, Some(&prep.task.page.id), "颜色分析"));
        let mut updates = Vec::new();
        let mut failed_ids = Vec::new();
        let mut first_err: Option<String> = None;
        for (r, item_res) in prep.targets.iter().zip(checked.into_iter()) {
            match item_res.and_then(|txt| if txt.trim().is_empty() { Err("OCR 返回空白文本".to_owned()) } else { Ok(txt) }) {
                Ok(txt) => {
                    let style = analyze_region_style(&prep.raw_rgb, [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32], lang);
                    updates.push((r.id.clone(), txt, style.text_color, style.stroke_color, style.bg_color, style.font_size, style.writing_mode));
                }
                Err(msg) => {
                    failed_ids.push(r.id.clone());
                    if first_err.is_none() {
                        first_err = Some(msg);
                    }
                }
            }
        }
        if updates.is_empty() {
            let msg = "OCR 引擎未能识别出任何有效文本（可能显存不足或模型异常）";
            emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "color", "failed", Some(elapsed_ms_since(color_started)), Some(&prep.task.page.id), "OCR 无有效文本"));
            mark_ocr_failed(db, book_id, &prep.task, msg);
            outcome.failed += 1;
            continue;
        }
        let db_c = Arc::clone(db);
        let pid = prep.task.page.id.clone();
        let failed_set: HashSet<String> = failed_ids.iter().cloned().collect();
        let save_res = tokio::task::spawn_blocking(move || commit_ocr_color_stage(&db_c, pid, updates, failed_ids, false))
            .await
            .map_err(|e| AppError::Channel(e.to_string()))?;
        if let Err(e) = save_res {
            let msg = e.to_string();
            emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "color", "failed", Some(elapsed_ms_since(color_started)), Some(&prep.task.page.id), &msg));
            mark_ocr_failed(db, book_id, &prep.task, &msg);
            outcome.failed += 1;
            continue;
        }
        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "color", "done", Some(elapsed_ms_since(color_started)), Some(&prep.task.page.id), "颜色分析完成"));
        if !failed_set.is_empty() {
            let partial = format!("部分气泡 OCR 识别失败（共 {} 处，原像素已保护）：{}", failed_set.len(), first_err.as_deref().unwrap_or("未知错误"));
            outcome.partial_ocr_msgs.insert(prep.task.page.id.clone(), partial);
        }
        outcome.ready_for_inpaint.push(prep.task);
    }
    Ok(())
}
