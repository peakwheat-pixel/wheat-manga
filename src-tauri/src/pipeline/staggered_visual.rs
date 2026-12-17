//! 错峰模式视觉三阶段分批协调器：1A 全卷检测 → 1B 全卷跨页 OCR → 1C 全卷擦除（每模型仅加载 1 次）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::ai::traits::ImageBuffer;
use crate::db::models::PageItem;
use crate::db::models_pipeline::PipelineProgressEvent;
use crate::db::repo_pipeline_commits::commit_detect_stage;
use crate::db::repo_regions::{mark_page_failed, DetectedRegionInsert};
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::image_prefetch::OrderedPrefetcher;
use crate::pipeline::mask_utils::decode_rgb_image;
use crate::pipeline::page_runner::PageRunConfig;
use crate::pipeline::staggered_inpaint_batch::{run_inpaint_phase, InpaintPageTask};
use crate::pipeline::staggered_ocr_batch::{run_ocr_phase, OcrPageTask};
use crate::pipeline::step_progress::{elapsed_ms_since, make_step_event};

pub(crate) struct VisualPhasesOutcome {
    pub translate_queue: Vec<PageItem>,
    pub ran_any_visual: bool,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub canceled: bool,
}

struct DetectTask {
    page: PageItem,
    display_idx: usize,
}

struct PreparedDetectPage {
    task: DetectTask,
    raw_rgb: ImageBuffer,
    prepared_input: Option<Box<dyn std::any::Any + Send>>,
}

fn visual_event(book_id: &str, page: &PageItem, message: String, page_index: usize, total_pages: usize) -> PipelineProgressEvent {
    PipelineProgressEvent {
        book_id: book_id.to_string(),
        page_id: Some(page.id.clone()),
        page_index,
        total_pages,
        stage: "visual".to_string(),
        message,
        mode: Some("staggered".to_string()),
        ..Default::default()
    }
}

fn emit_skipped_steps<F: FnMut(PipelineProgressEvent)>(
    book_id: &str, page_id: &str, display_idx: usize, total_pages: usize, steps: &[&str], emit: &mut F,
) {
    for &step in steps {
        emit(make_step_event(book_id, "staggered", display_idx, total_pages, step, "skipped", Some(0), Some(page_id), "已完成，跳过"));
    }
}

/// 执行错峰模式全部视觉阶段（1A 检测 → 1B OCR+颜色 → 1C 擦除），严格单模型驻留显存并保持断点续跑与双锁保护
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_visual_phases<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>,
    pages: &[PageItem],
    cfg: &PageRunConfig<'_>,
    book_id: &str,
    incremental: bool,
    cancel_flag: &Arc<AtomicBool>,
    is_inpaint_only: impl Fn(&PageItem) -> bool,
    is_translate_resume: impl Fn(&PageItem) -> bool,
    emit: &mut F,
) -> AppResult<VisualPhasesOutcome> {
    let total_pages = pages.len();
    let mut out = VisualPhasesOutcome {
        translate_queue: Vec::new(),
        ran_any_visual: false,
        succeeded: 0,
        failed: 0,
        skipped: 0,
        canceled: false,
    };

    let mut detect_tasks: Vec<DetectTask> = Vec::new();
    let mut ocr_tasks: Vec<OcrPageTask> = Vec::new();
    let mut inpaint_tasks: Vec<InpaintPageTask> = Vec::new();
    let mut page_order: HashMap<String, (usize, PageItem)> = HashMap::with_capacity(total_pages);

    for (idx, page) in pages.iter().enumerate() {
        let display_idx = idx + 1;
        page_order.insert(page.id.clone(), (idx, page.clone()));
        if page.page_locked {
            out.skipped += 1;
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect", "ocr", "color", "inpaint", "save"], emit);
            continue;
        }
        if is_translate_resume(page) {
            out.translate_queue.push(page.clone());
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect", "ocr", "color", "inpaint", "save"], emit);
            continue;
        }
        if is_inpaint_only(page) {
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect", "ocr", "color"], emit);
            inpaint_tasks.push(InpaintPageTask { page: page.clone(), display_idx, inpaint_only: true, retry_incremental: false });
            continue;
        }
        let clean_ocr_resume = incremental && page.status == "detected" && page.error_stage.is_none() && page.error_message.is_none();
        let clean_inpaint_resume = incremental && page.status == "ocr_done" && page.error_stage.is_none() && page.error_message.is_none();
        if clean_ocr_resume {
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect"], emit);
            ocr_tasks.push(OcrPageTask { page: page.clone(), display_idx, retry_only_failed: false });
        } else if clean_inpaint_resume {
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect", "ocr", "color"], emit);
            inpaint_tasks.push(InpaintPageTask { page: page.clone(), display_idx, inpaint_only: false, retry_incremental: false });
        } else if cfg.retry_only_failed_branch && page.error_stage.as_deref() == Some("ocr") {
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect"], emit);
            ocr_tasks.push(OcrPageTask { page: page.clone(), display_idx, retry_only_failed: true });
        } else if cfg.retry_only_failed_branch
            && !matches!(page.status.as_str(), "pending" | "detected")
            && !matches!(page.error_stage.as_deref(), Some("detect" | "ocr"))
        {
            emit_skipped_steps(book_id, &page.id, display_idx, total_pages, &["detect", "ocr", "color"], emit);
            inpaint_tasks.push(InpaintPageTask { page: page.clone(), display_idx, inpaint_only: false, retry_incremental: true });
        } else {
            detect_tasks.push(DetectTask { page: page.clone(), display_idx });
        }
    }

    let sfx_skip = cfg.book.sfx_policy == "skip";
    let lang = cfg.book.language_hint.clone();

    // ── 阶段 1A：全卷检测（RF-DETR 加载 1 次 + 2 线程预取解码与缩放）──
    if !detect_tasks.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        out.ran_any_visual = true;
        let det_total = detect_tasks.len();
        match cfg.hub.get_detector_with_pref(cfg.registry, cfg.active_detector) {
            Ok(detector) => {
                detector.set_conf_threshold(cfg.detector_conf_threshold);
                let db_pf = Arc::clone(db);
                let det_pf = Arc::clone(&detector);
                let mut prefetcher = OrderedPrefetcher::spawn(detect_tasks, 2, 4, Arc::clone(cancel_flag), move |t| {
                    match read_page_raw(&db_pf, &t.page.id).and_then(|p| decode_rgb_image(&p.bytes)) {
                        Ok(raw_rgb) => {
                            let prepared_input = det_pf.prepare_detect(&raw_rgb);
                            Ok(PreparedDetectPage { task: t, raw_rgb, prepared_input })
                        }
                        Err(e) => Err((t, e)),
                    }
                });
                let mut done_in_phase = 0usize;
                while let Some((_, item)) = prefetcher.next_item() {
                    if cancel_flag.load(Ordering::Relaxed) { out.canceled = true; break; }
                    done_in_phase += 1;
                    let prep = match item {
                        Ok(p) => p,
                        Err((task, e)) => {
                            let msg = e.to_string();
                            emit(make_step_event(book_id, "staggered", task.display_idx, total_pages, "detect", "failed", Some(0), Some(&task.page.id), &msg));
                            let _ = mark_page_failed(db, task.page.id.clone(), "detect".into(), msg);
                            out.failed += 1;
                            continue;
                        }
                    };
                    emit(visual_event(book_id, &prep.task.page, format!("错峰 1A/2 · 文字检测 第 {done_in_phase}/{det_total} 页（第 {} 页）", prep.task.page.page_index + 1), prep.task.display_idx, total_pages));
                    if cancel_flag.load(Ordering::Relaxed) { out.canceled = true; break; }
                    let det_started = Instant::now();
                    emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "detect", "started", None, Some(&prep.task.page.id), "文字检测"));
                    let (det_c, lang_c, raw_rgb, prepared_in) = (Arc::clone(&detector), lang.clone(), prep.raw_rgb, prep.prepared_input);
                    let det_res = tokio::task::spawn_blocking(move || match prepared_in {
                        Some(p) => det_c.detect_prepared(&raw_rgb, &lang_c, p),
                        None => det_c.detect(&raw_rgb, &lang_c),
                    })
                    .await
                    .map_err(|e| AppError::Channel(format!("检测任务异常退出: {e}")))?;
                    match det_res {
                        Ok(detected) => {
                            let inserts: Vec<DetectedRegionInsert> = detected.iter().enumerate().map(|(i, d)| DetectedRegionInsert {
                                sort_order: i as i64, panel_index: d.panel_index.map(|v| v as i64),
                                bbox_x: d.bbox[0] as f64, bbox_y: d.bbox[1] as f64, bbox_w: d.bbox[2] as f64, bbox_h: d.bbox[3] as f64,
                                polygon_json: d.polygon.clone().and_then(|p| serde_json::to_string(&p).ok()),
                                in_bubble: d.in_bubble, is_sfx: d.is_sfx,
                                writing_mode: if matches!(lang.as_str(), "ko" | "en") || d.bbox[2] > d.bbox[3] * 1.15 { "horizontal" } else { "vertical" }.into(),
                            }).collect();
                            let (db_c, pid) = (Arc::clone(db), prep.task.page.id.clone());
                            let commit_res = tokio::task::spawn_blocking(move || commit_detect_stage(&db_c, pid, &detected, inserts, sfx_skip))
                                .await
                                .map_err(|e| AppError::Channel(e.to_string()))?;
                            match commit_res {
                                Ok(_) => {
                                    emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "detect", "done", Some(elapsed_ms_since(det_started)), Some(&prep.task.page.id), "文字检测完成"));
                                    ocr_tasks.push(OcrPageTask { page: prep.task.page, display_idx: prep.task.display_idx, retry_only_failed: false });
                                }
                                Err(e) => {
                                    let msg = e.to_string();
                                    emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "detect", "failed", Some(elapsed_ms_since(det_started)), Some(&prep.task.page.id), &msg));
                                    let _ = mark_page_failed(db, prep.task.page.id.clone(), "detect".into(), msg);
                                    out.failed += 1;
                                }
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            crate::logging::log_error("staggered", "detect", &msg, serde_json::json!({ "book_id": book_id, "page_id": prep.task.page.id }));
                            emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "detect", "failed", Some(elapsed_ms_since(det_started)), Some(&prep.task.page.id), &msg));
                            let _ = mark_page_failed(db, prep.task.page.id.clone(), "detect".into(), msg);
                            out.failed += 1;
                        }
                    }
                }
                prefetcher.stop_and_join();
            }
            Err(e) => {
                let msg = e.to_string();
                for task in &detect_tasks {
                    emit(make_step_event(book_id, "staggered", task.display_idx, total_pages, "detect", "failed", Some(0), Some(&task.page.id), &msg));
                    let _ = mark_page_failed(db, task.page.id.clone(), "detect".into(), msg.clone());
                    out.failed += 1;
                }
            }
        }
        cfg.hub.release_detector();
    }

    // ── 阶段 1B：全卷跨页大 Batch OCR + 颜色（Hayai 加载 1 次）──
    let mut partial_ocr_msgs: HashMap<String, String> = HashMap::new();
    if !out.canceled && !ocr_tasks.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        out.ran_any_visual = true;
        ocr_tasks.sort_by_key(|t| t.display_idx);
        emit(visual_event(book_id, &ocr_tasks[0].page, format!("错峰 1B/2 · 批量文字识别（共 {} 页）", ocr_tasks.len()), ocr_tasks[0].display_idx, total_pages));
        if !cancel_flag.load(Ordering::Relaxed) {
            let ocr_out = run_ocr_phase(db, cfg, book_id, total_pages, ocr_tasks, cancel_flag, emit).await?;
            out.failed += ocr_out.failed;
            out.canceled = out.canceled || ocr_out.canceled;
            partial_ocr_msgs = ocr_out.partial_ocr_msgs;
            for task in ocr_out.ready_for_inpaint {
                inpaint_tasks.push(InpaintPageTask {
                    page: task.page, display_idx: task.display_idx, inpaint_only: false, retry_incremental: task.retry_only_failed,
                });
            }
        } else {
            out.canceled = true;
        }
        cfg.hub.release_ocr();
    }

    // ── 阶段 1C：全卷擦除（LaMa 加载 1 次 + 异步快压 PNG 落盘）──
    if !out.canceled && !inpaint_tasks.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        out.ran_any_visual = true;
        let inp_out = run_inpaint_phase(db, cfg, book_id, total_pages, inpaint_tasks, &partial_ocr_msgs, &page_order, cancel_flag, emit).await?;
        out.translate_queue.extend(inp_out.ready_for_translate);
        out.succeeded += inp_out.succeeded_inpaint_only;
        out.failed += inp_out.failed;
        out.canceled = out.canceled || inp_out.canceled;
    }

    out.translate_queue.sort_by_key(|p| page_order.get(&p.id).map(|(i, _)| *i).unwrap_or(usize::MAX));
    Ok(out)
}
