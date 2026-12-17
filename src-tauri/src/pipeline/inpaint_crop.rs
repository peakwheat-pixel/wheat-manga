use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::Arc;

use crate::ai::color::analyze_region_style;
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::pipeline::clean_writer::save_clean_png_fast_atomic;
use crate::pipeline::inpaint_cluster::{inpaint_by_clusters, plan_inpaint_clusters, PixelRect};
use crate::pipeline::mask_morph::adaptive_inpaint_dilate_px;
use crate::pipeline::mask_utils::{build_inpaint_mask, build_region_mask, decode_rgb_image, parse_hex_rgb};

pub struct PageInpaintJob<'a> {
    pub book_id: &'a str,
    pub page_id: &'a str,
    pub existing_clean_rel: Option<&'a str>,
    pub raw_rgb: &'a ImageBuffer,
    pub regions: &'a [RegionItem],
    pub rle_map: Option<&'a HashMap<String, Vec<u8>>>,
    pub sfx_skip: bool,
    pub strategy: InpaintStrategy,
    pub mask_dilate_offset: i32,
}

/// CPU 预备完成的擦除工作包（可由预取线程池提前构建，交由 GPU 主线程零等待推理）
pub(crate) struct PreparedInpaintWork {
    pub clean_rel: String,
    pub base_rgb: ImageBuffer,
    pub raw_rgb: Arc<ImageBuffer>,
    pub has_existing_clean: bool,
    pub locked_mask: Option<MaskBuffer>,
    pub lama_mask: Option<MaskBuffer>,
    pub lama_targets: Vec<RegionItem>,
    pub clusters: Option<Vec<PixelRect>>,
}

impl PreparedInpaintWork {
    pub(crate) fn needs_gpu(&self) -> bool {
        self.lama_mask.is_some() && !self.lama_targets.is_empty()
    }
}

pub fn run_page_inpaint<F>(db: &DbManager, job: &PageInpaintJob<'_>, get_inpainter: F) -> AppResult<String>
where
    F: FnOnce() -> AppResult<Arc<dyn InpaintEngine>>,
{
    run_page_inpaint_filtered(db, job, None, None, get_inpainter)
}

/// CPU 阶段预备擦除底图、保护掩膜、纯色快填与气泡簇 ROI（零 GPU 调用）
pub(crate) fn prepare_inpaint_work(
    db: &DbManager,
    job: &PageInpaintJob<'_>,
    raw_arc: Arc<ImageBuffer>,
    only_region_id: Option<&str>,
    skip_region_ids: Option<&HashSet<String>>,
) -> AppResult<PreparedInpaintWork> {
    let blocked = |r: &RegionItem| {
        r.inpaint_locked
            || (job.sfx_skip && r.is_sfx)
            || super::retry::flag(r, "ocr_failed")
            || skip_region_ids.is_some_and(|s| s.contains(&r.id))
    };
    let targets: Vec<&RegionItem> = job
        .regions
        .iter()
        .filter(|r| !blocked(r) && only_region_id.is_none_or(|id| r.id == id))
        .collect();
    let locked_refs: Vec<&RegionItem> = job.regions.iter().filter(|r| r.inpaint_locked).collect();
    let protected_refs: Vec<&RegionItem> = job
        .regions
        .iter()
        .filter(|r| {
            r.inpaint_locked
                || super::retry::flag(r, "ocr_failed")
                || skip_region_ids.is_some_and(|s| s.contains(&r.id))
        })
        .collect();
    let locked_mask = (!protected_refs.is_empty()).then(|| {
        let bounds: Vec<_> = protected_refs.iter().map(|r| { let mut s = (**r).clone(); s.polygon_json = None; s }).collect();
        let refs: Vec<_> = bounds.iter().collect();
        build_region_mask(job.raw_rgb.width, job.raw_rgb.height, &refs, None, 5)
    });

    let clean_rel = format!("cache/clean/{}/{}.png", job.book_id, job.page_id);
    let has_existing_clean;
    let mut base_rgb = if let Some(abs) = job.existing_clean_rel.and_then(|rel| db.paths().resolve_clean_image(rel)).filter(|p| p.is_file()) {
        match fs::read(&abs).ok().and_then(|b| decode_rgb_image(&b).ok()).filter(|i| i.width == job.raw_rgb.width && i.height == job.raw_rgb.height) {
            Some(img) => { has_existing_clean = true; img }
            None => {
                if !locked_refs.is_empty() {
                    return Err(AppError::Validation("已有擦除底图已损坏，因包含擦除锁定框而拒绝回退原图覆盖，请先检查缓存或解锁后重试".into()));
                }
                has_existing_clean = false;
                job.raw_rgb.clone()
            }
        }
    } else {
        if !locked_refs.is_empty() {
            return Err(AppError::Validation("擦除底图缺失且页内包含擦除锁定框，拒绝以原图为基底覆盖，请先恢复缓存或解锁后重试".into()));
        }
        has_existing_clean = false;
        job.raw_rgb.clone()
    };

    if targets.is_empty() {
        return Ok(PreparedInpaintWork {
            clean_rel, base_rgb, raw_rgb: raw_arc, has_existing_clean,
            locked_mask, lama_mask: None, lama_targets: Vec::new(), clusters: None,
        });
    }

    let mut lama_targets: Vec<&RegionItem> = Vec::new();
    for r in &targets {
        let use_solid = match job.strategy {
            InpaintStrategy::Lama => false,
            InpaintStrategy::Auto => {
                if !r.in_bubble {
                    false
                } else {
                    let bbox = [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32];
                    analyze_region_style(job.raw_rgb, bbox, "auto").outer_ring_low_variance
                }
            }
            InpaintStrategy::SolidFill => r.in_bubble,
        };
        if use_solid {
            let bbox = [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32];
            let sample = analyze_region_style(job.raw_rgb, bbox, "auto");
            let fill = parse_hex_rgb(sample.bg_color.as_deref().unwrap_or("#ffffff"));
            let m = build_inpaint_mask(job.raw_rgb.width, job.raw_rgb.height, &[r], job.rle_map, job.mask_dilate_offset);
            for (idx, &mv) in m.data.iter().enumerate() {
                if mv > 127 && locked_mask.as_ref().is_none_or(|lm| lm.data[idx] == 0) {
                    let p = idx * 3;
                    base_rgb.rgb[p..p + 3].copy_from_slice(&fill);
                }
            }
        } else {
            lama_targets.push(*r);
        }
    }

    if lama_targets.is_empty() {
        return Ok(PreparedInpaintWork {
            clean_rel, base_rgb, raw_rgb: raw_arc, has_existing_clean,
            locked_mask, lama_mask: None, lama_targets: Vec::new(), clusters: None,
        });
    }

    let mut lama_mask = build_inpaint_mask(
        job.raw_rgb.width, job.raw_rgb.height, &lama_targets, job.rle_map, job.mask_dilate_offset,
    );
    if let Some(ref lm) = locked_mask {
        for (mv, &lv) in lama_mask.data.iter_mut().zip(lm.data.iter()) {
            if lv > 127 { *mv = 0; }
        }
    }
    let clusters = if !has_existing_clean {
        let extra_pad = adaptive_inpaint_dilate_px(job.raw_rgb.width, job.raw_rgb.height, job.mask_dilate_offset);
        plan_inpaint_clusters(job.raw_rgb.width, job.raw_rgb.height, &lama_mask, &lama_targets, extra_pad)
    } else {
        None
    };

    Ok(PreparedInpaintWork {
        clean_rel,
        base_rgb,
        raw_rgb: raw_arc,
        has_existing_clean,
        locked_mask,
        lama_mask: Some(lama_mask),
        lama_targets: lama_targets.into_iter().cloned().collect(),
        clusters,
    })
}

/// GPU 阶段消费预备工作包完成擦除，返回修复后的整页像素缓冲（不落盘）
pub(crate) fn execute_inpaint_work(
    mut work: PreparedInpaintWork,
    inpainter: Option<&dyn InpaintEngine>,
) -> AppResult<(String, ImageBuffer)> {
    let Some(effective_mask) = work.lama_mask.take() else {
        return Ok((work.clean_rel, work.base_rgb));
    };
    if work.lama_targets.is_empty() {
        return Ok((work.clean_rel, work.base_rgb));
    }
    let inp = inpainter.ok_or_else(|| AppError::Validation("缺少擦除推理引擎实例".to_string()))?;
    if work.has_existing_clean {
        let refs: Vec<&RegionItem> = work.lama_targets.iter().collect();
        inpaint_local_crop(&mut work.base_rgb, &work.raw_rgb, &effective_mask, work.locked_mask.as_ref(), &refs, inp)?;
    } else if let Some(ref clusters) = work.clusters {
        inpaint_by_clusters(&mut work.base_rgb, &work.raw_rgb, &effective_mask, clusters, inp)?;
    } else {
        let mut lama_input = work.base_rgb.clone();
        for (idx, &mv) in effective_mask.data.iter().enumerate() {
            if mv > 127 {
                let p = idx * 3;
                lama_input.rgb[p..p + 3].copy_from_slice(&work.raw_rgb.rgb[p..p + 3]);
            }
        }
        let repaired = inp.inpaint(&lama_input, &effective_mask)?;
        let expected_len = (work.raw_rgb.width as usize) * (work.raw_rgb.height as usize) * 3;
        if repaired.width != work.raw_rgb.width || repaired.height != work.raw_rgb.height || repaired.rgb.len() != expected_len {
            return Err(AppError::Validation(format!(
                "擦除引擎输出尺寸 ({}x{}) 与原图 ({}x{}) 不一致",
                repaired.width, repaired.height, work.raw_rgb.width, work.raw_rgb.height
            )));
        }
        for (idx, &mv) in effective_mask.data.iter().enumerate() {
            if mv > 127 {
                let p = idx * 3;
                work.base_rgb.rgb[p..p + 3].copy_from_slice(&repaired.rgb[p..p + 3]);
            }
        }
    }
    Ok((work.clean_rel, work.base_rgb))
}

/// 按策略与目标过滤执行擦除：锁定框使用 5px 完整膨胀掩膜防边缘被邻框覆盖；支持单框/局部失败跳过
pub fn run_page_inpaint_filtered<F>(
    db: &DbManager,
    job: &PageInpaintJob<'_>,
    only_region_id: Option<&str>,
    skip_region_ids: Option<&HashSet<String>>,
    get_inpainter: F,
) -> AppResult<String>
where
    F: FnOnce() -> AppResult<Arc<dyn InpaintEngine>>,
{
    let raw_arc = Arc::new(job.raw_rgb.clone());
    let work = prepare_inpaint_work(db, job, raw_arc, only_region_id, skip_region_ids)?;
    let inp_arc = if work.needs_gpu() { Some(get_inpainter()?) } else { None };
    let (clean_rel, out_rgb) = execute_inpaint_work(work, inp_arc.as_deref())?;
    save_clean_png_fast_atomic(db, job.book_id, job.page_id, &out_rgb)?;
    Ok(clean_rel)
}

fn inpaint_local_crop(
    base_rgb: &mut ImageBuffer, raw_rgb: &ImageBuffer, lama_mask: &MaskBuffer,
    locked_mask: Option<&MaskBuffer>, targets: &[&RegionItem], inpainter: &dyn InpaintEngine,
) -> AppResult<()> {
    let (w, h, pad) = (raw_rgb.width, raw_rgb.height, 96u32);
    if w == 0 || h == 0 || targets.is_empty() { return Ok(()); }
    let clamp01 = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 };
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    for r in targets {
        let (bx, by, bw, bh) = (clamp01(r.bbox_x), clamp01(r.bbox_y), clamp01(r.bbox_w), clamp01(r.bbox_h));
        min_x = min_x.min(((bx * w as f32).floor() as u32).saturating_sub(pad));
        min_y = min_y.min(((by * h as f32).floor() as u32).saturating_sub(pad));
        max_x = max_x.max((((bx + bw) * w as f32).ceil() as u32).saturating_add(pad).min(w));
        max_y = max_y.max((((by + bh) * h as f32).ceil() as u32).saturating_add(pad).min(h));
    }
    let (min_x, min_y) = (min_x.min(w.saturating_sub(1)), min_y.min(h.saturating_sub(1)));
    let cw = max_x.saturating_sub(min_x).max(16).min(w.saturating_sub(min_x));
    let ch = max_y.saturating_sub(min_y).max(16).min(h.saturating_sub(min_y));
    if cw == 0 || ch == 0 { return Ok(()); }

    let (mut crop_rgb, mut crop_mask) = (vec![0u8; (cw * ch * 3) as usize], vec![0u8; (cw * ch) as usize]);
    for dy in 0..ch {
        for dx in 0..cw {
            let (page_idx, local_idx) = (((min_y + dy) * w + (min_x + dx)) as usize, (dy * cw + dx) as usize);
            let is_target = !locked_mask.is_some_and(|lm| lm.data[page_idx] > 127) && lama_mask.data[page_idx] > 127;
            let src_buf = if is_target { &raw_rgb.rgb } else { &base_rgb.rgb };
            crop_rgb[local_idx * 3..local_idx * 3 + 3].copy_from_slice(&src_buf[page_idx * 3..page_idx * 3 + 3]);
            crop_mask[local_idx] = if is_target { 255 } else { 0 };
        }
    }
    let repaired = inpainter.inpaint(
        &ImageBuffer { width: cw, height: ch, rgb: crop_rgb },
        &MaskBuffer { width: cw, height: ch, data: crop_mask.clone() },
    )?;
    if repaired.width != cw || repaired.height != ch || repaired.rgb.len() != (cw as usize) * (ch as usize) * 3 {
        return Err(AppError::Validation(format!("局部擦除引擎输出尺寸 ({}x{}) 与裁剪区 ({cw}x{ch}) 不一致", repaired.width, repaired.height)));
    }
    for dy in 0..ch {
        for dx in 0..cw {
            let (local_idx, page_idx) = ((dy * cw + dx) as usize, ((min_y + dy) * w + (min_x + dx)) as usize);
            if !locked_mask.is_some_and(|lm| lm.data[page_idx] > 127) && crop_mask[local_idx] > 127 {
                base_rgb.rgb[page_idx * 3..page_idx * 3 + 3].copy_from_slice(&repaired.rgb[local_idx * 3..local_idx * 3 + 3]);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn save_clean_png_atomic(
    db: &DbManager, book_id: &str, page_id: &str, buf: &ImageBuffer,
) -> AppResult<()> {
    save_clean_png_fast_atomic(db, book_id, page_id, buf)
}
