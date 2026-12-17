//! 错峰模式阶段 1C：单次懒加载 LaMa + 2 线程 CPU 预取与掩膜构建 + 气泡簇 ROI 推理 + 2 线程异步快压 PNG 落盘。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::ai::traits::InpaintEngine;
use crate::db::models::PageItem;
use crate::db::models_pipeline::PipelineProgressEvent;
use crate::db::repo_regions::{
    list_page_regions, mark_partial_ocr_failure, update_page_inpaint_result, BranchState,
};
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::read_page_raw;
use crate::pipeline::clean_writer::{AsyncCleanWriter, CleanWriteOutcome, CleanWriteTask};
use crate::pipeline::image_prefetch::OrderedPrefetcher;
use crate::pipeline::inpaint_crop::{
    execute_inpaint_work, prepare_inpaint_work, PageInpaintJob, PreparedInpaintWork,
};
use crate::pipeline::mask_utils::decode_rgb_image;
use crate::pipeline::page_runner::PageRunConfig;
use crate::pipeline::retry;
use crate::pipeline::step_progress::{elapsed_ms_since, make_step_event};

pub(crate) struct InpaintPageTask {
    pub page: PageItem,
    pub display_idx: usize,
    pub inpaint_only: bool,
    pub retry_incremental: bool,
}

pub(crate) struct InpaintPhaseOutcome {
    pub ready_for_translate: Vec<PageItem>,
    pub succeeded_inpaint_only: usize,
    pub failed: usize,
    pub canceled: bool,
}

struct PreparedInpaintPage {
    task: InpaintPageTask,
    painting_ids: Vec<String>,
    work: PreparedInpaintWork,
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

/// 执行阶段 1C：单次常驻 LaMa 擦除全部待擦页，PNG 压缩与落库完全在后台线程与 GPU 重叠执行
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_inpaint_phase<F: FnMut(PipelineProgressEvent)>(
    db: &Arc<DbManager>,
    cfg: &PageRunConfig<'_>,
    book_id: &str,
    total_pages: usize,
    mut tasks: Vec<InpaintPageTask>,
    partial_ocr_msgs: &HashMap<String, String>,
    page_order: &HashMap<String, (usize, PageItem)>,
    cancel_flag: &Arc<AtomicBool>,
    emit: &mut F,
) -> AppResult<InpaintPhaseOutcome> {
    let mut out = InpaintPhaseOutcome {
        ready_for_translate: Vec::new(),
        succeeded_inpaint_only: 0,
        failed: 0,
        canceled: false,
    };
    if tasks.is_empty() || cancel_flag.load(Ordering::Relaxed) {
        out.canceled = cancel_flag.load(Ordering::Relaxed);
        return Ok(out);
    }

    tasks.sort_by_key(|t| t.display_idx);
    let inp_total = tasks.len();
    let sfx_skip = cfg.book.sfx_policy == "skip";
    let db_pf = Arc::clone(db);
    let bid_pf = book_id.to_string();
    let strat = cfg.strategy;
    let dil_off = cfg.mask_dilate_offset;

    let mut prefetcher = OrderedPrefetcher::spawn(tasks, 2, 4, Arc::clone(cancel_flag), move |t| {
        let raw_rgb = match read_page_raw(&db_pf, &t.page.id).and_then(|p| decode_rgb_image(&p.bytes)) {
            Ok(img) => Arc::new(img),
            Err(e) => return Err((t, e)),
        };
        let regions = match list_page_regions(&db_pf, &t.page.id) {
            Ok(r) => r,
            Err(e) => return Err((t, e)),
        };
        let clean_exists = t
            .page
            .clean_image_path
            .as_deref()
            .and_then(|p| db_pf.paths().resolve_clean_image(p))
            .is_some_and(|abs| abs.is_file());
        let pending_paint = retry::marked(&regions, "inpaint_pending");
        let incremental_crop = t.retry_incremental && clean_exists && !pending_paint.is_empty();
        let skip: HashSet<String> = retry::marked(&regions, "ocr_failed");
        let paint_regions: Vec<_> = regions
            .iter()
            .filter(|r| !incremental_crop || pending_paint.contains(&r.id) || r.inpaint_locked || skip.contains(&r.id) || (sfx_skip && r.is_sfx))
            .cloned()
            .collect();
        let painting_ids: Vec<String> = paint_regions
            .iter()
            .filter(|r| !skip.contains(&r.id) && !r.inpaint_locked && !(sfx_skip && r.is_sfx))
            .map(|r| r.id.clone())
            .collect();
        let job = PageInpaintJob {
            book_id: &bid_pf,
            page_id: &t.page.id,
            existing_clean_rel: t.page.clean_image_path.as_deref(),
            raw_rgb: &raw_rgb,
            regions: &paint_regions,
            rle_map: None,
            sfx_skip,
            strategy: strat,
            mask_dilate_offset: dil_off,
        };
        match prepare_inpaint_work(&db_pf, &job, Arc::clone(&raw_rgb), None, Some(&skip)) {
            Ok(work) => Ok(PreparedInpaintPage { task: t, painting_ids, work }),
            Err(e) => Err((t, e)),
        }
    });

    let writer = AsyncCleanWriter::spawn(Arc::clone(db), 2, 4);
    let mut inpainter_slot: Option<Arc<dyn InpaintEngine>> = None;
    let mut done_in_phase = 0usize;

    let handle_outcomes = |outcomes: Vec<CleanWriteOutcome>, out: &mut InpaintPhaseOutcome, emit: &mut F| {
        for item in outcomes {
            match item.result {
                Ok(()) => {
                    emit(make_step_event(book_id, "staggered", item.page_index, total_pages, "inpaint", "done", Some(item.gpu_elapsed_ms), Some(&item.page_id), "文字修复完成"));
                    if let Some(partial_msg) = partial_ocr_msgs.get(&item.page_id) {
                        let _ = mark_partial_ocr_failure(db, item.page_id.clone(), partial_msg.clone());
                        out.failed += 1;
                    } else {
                        emit(make_step_event(book_id, "staggered", item.page_index, total_pages, "save", "done", Some(0), Some(&item.page_id), "保存结果完成"));
                        if item.inpaint_only {
                            out.succeeded_inpaint_only += 1;
                        } else if let Some((_, page)) = page_order.get(&item.page_id) {
                            out.ready_for_translate.push(page.clone());
                        }
                    }
                }
                Err(e) => {
                    emit(make_step_event(book_id, "staggered", item.page_index, total_pages, "inpaint", "failed", Some(item.gpu_elapsed_ms), Some(&item.page_id), &e.to_string()));
                    out.failed += 1;
                }
            }
        }
    };

    while let Some((_, item)) = prefetcher.next_item() {
        handle_outcomes(writer.drain_ready(), &mut out, emit);
        if cancel_flag.load(Ordering::Relaxed) {
            out.canceled = true;
            break;
        }
        done_in_phase += 1;
        let prep = match item {
            Ok(p) => p,
            Err((task, e)) => {
                let msg = e.to_string();
                emit(make_step_event(book_id, "staggered", task.display_idx, total_pages, "inpaint", "failed", Some(0), Some(&task.page.id), &msg));
                let _ = update_page_inpaint_result(db, task.page.id.clone(), BranchState::Failed, None, Some(format!("擦除失败: {msg}")));
                out.failed += 1;
                continue;
            }
        };
        emit(visual_event(book_id, &prep.task.page, format!("错峰 1C/2 · 文字修复 第 {done_in_phase}/{inp_total} 页（第 {} 页）", prep.task.page.page_index + 1), prep.task.display_idx, total_pages));
        if cancel_flag.load(Ordering::Relaxed) {
            out.canceled = true;
            break;
        }
        let inp_started = Instant::now();
        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "inpaint", "started", None, Some(&prep.task.page.id), "文字修复"));
        let inp_arc = if prep.work.needs_gpu() {
            if inpainter_slot.is_none() {
                match cfg.hub.get_inpainter_with_pref(cfg.registry, cfg.active_inpaint) {
                    Ok(eng) => inpainter_slot = Some(eng),
                    Err(e) => {
                        let msg = e.to_string();
                        emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "inpaint", "failed", Some(elapsed_ms_since(inp_started)), Some(&prep.task.page.id), &msg));
                        let _ = update_page_inpaint_result(db, prep.task.page.id.clone(), BranchState::Failed, None, Some(format!("擦除失败: {msg}")));
                        out.failed += 1;
                        continue;
                    }
                }
            }
            inpainter_slot.clone()
        } else {
            None
        };
        let work = prep.work;
        let gpu_res = tokio::task::spawn_blocking(move || execute_inpaint_work(work, inp_arc.as_deref()))
            .await
            .map_err(|e| AppError::Channel(format!("擦除任务异常退出: {e}")))?;
        let gpu_ms = elapsed_ms_since(inp_started);
        match gpu_res {
            Ok((clean_rel, out_rgb)) => {
                writer.submit(CleanWriteTask {
                    book_id: book_id.to_string(),
                    page_id: prep.task.page.id.clone(),
                    page_index: prep.task.display_idx,
                    inpaint_only: prep.task.inpaint_only,
                    painting_ids: prep.painting_ids,
                    clean_rel,
                    image: out_rgb,
                    gpu_elapsed_ms: gpu_ms,
                })?;
            }
            Err(e) => {
                let msg = e.to_string();
                crate::logging::log_error("staggered", "inpaint", &msg, serde_json::json!({ "book_id": book_id, "page_id": prep.task.page.id }));
                emit(make_step_event(book_id, "staggered", prep.task.display_idx, total_pages, "inpaint", "failed", Some(gpu_ms), Some(&prep.task.page.id), &msg));
                let _ = update_page_inpaint_result(db, prep.task.page.id.clone(), BranchState::Failed, None, Some(format!("擦除失败: {msg}")));
                out.failed += 1;
            }
        }
    }
    prefetcher.stop_and_join();
    handle_outcomes(writer.finish(), &mut out, emit);
    Ok(out)
}
