use std::collections::{HashMap, HashSet};
use std::fs;

use std::sync::Arc;

use image::RgbImage;

use crate::ai::color::analyze_region_style;
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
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

pub fn run_page_inpaint<F>(db: &DbManager, job: &PageInpaintJob<'_>, get_inpainter: F) -> AppResult<String>
where
    F: FnOnce() -> AppResult<Arc<dyn InpaintEngine>>,
{
    run_page_inpaint_filtered(db, job, None, None, get_inpainter)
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
    let blocked = |r: &RegionItem| {
        r.inpaint_locked || (job.sfx_skip && r.is_sfx)
            || super::retry::flag(r, "ocr_failed")
            || skip_region_ids.is_some_and(|s| s.contains(&r.id))
    };
    let targets: Vec<&RegionItem> = job
        .regions
        .iter()
        .filter(|r| {
            !blocked(r)
                && only_region_id.is_none_or(|id| r.id == id)

        })
        .collect();
    let locked_refs: Vec<&RegionItem> = job.regions.iter().filter(|r| r.inpaint_locked).collect();
    // 仅保护真实锁定框、OCR 失败待救框及外部指定跳过框；不把拟声词放入保护掩膜，防止大图框护住叠加的正常对白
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
        // 保护范围永远来自已保存框，不能被新检测的稀疏分割或近邻匹配缩小。
        let bounds: Vec<_> = protected_refs.iter().map(|r| {
            let mut saved = (**r).clone();
            saved.polygon_json = None;
            saved
        }).collect();
        let refs: Vec<_> = bounds.iter().collect();
        build_region_mask(job.raw_rgb.width, job.raw_rgb.height, &refs, None, 5)
    });

    let clean_rel = format!("cache/clean/{}/{}.png", job.book_id, job.page_id);
    let has_existing_clean;
    let mut base_rgb = if let Some(abs) = job
        .existing_clean_rel
        .and_then(|rel| db.paths().resolve_clean_image(rel))
        .filter(|p| p.is_file())
    {
        let decoded = fs::read(&abs)
            .ok()
            .and_then(|bytes| decode_rgb_image(&bytes).ok())
            .filter(|img| img.width == job.raw_rgb.width && img.height == job.raw_rgb.height);
        match decoded {
            Some(img) => {
                has_existing_clean = true;
                img
            }
            None => {
                if !locked_refs.is_empty() {
                    return Err(AppError::Validation(
                        "已有擦除底图已损坏，因包含擦除锁定框而拒绝回退原图覆盖，请先检查缓存或解锁后重试".to_string(),
                    ));
                }
                has_existing_clean = false;
                job.raw_rgb.clone()
            }
        }
    } else {
        if !locked_refs.is_empty() {
            return Err(AppError::Validation(
                "擦除底图缺失且页内包含擦除锁定框，拒绝以原图为基底覆盖，请先恢复缓存或解锁后重试".to_string(),
            ));
        }
        has_existing_clean = false;
        job.raw_rgb.clone()
    };

    if targets.is_empty() {
        save_clean_png_atomic(db, job.book_id, job.page_id, &base_rgb)?;
        return Ok(clean_rel);
    }

    let mut lama_targets = Vec::new();
    for r in &targets {
        let bbox = [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32];
        let sample = analyze_region_style(job.raw_rgb, bbox, "auto");
        let use_solid = match job.strategy {
            InpaintStrategy::Lama => false,
            InpaintStrategy::Auto => r.in_bubble && sample.outer_ring_low_variance,
            InpaintStrategy::SolidFill => r.in_bubble,
        };
        if use_solid {
            let fill = parse_hex_rgb(sample.bg_color.as_deref().unwrap_or("#ffffff"));
            let m = build_inpaint_mask(
                job.raw_rgb.width,
                job.raw_rgb.height,
                &[r],
                job.rle_map,
                job.mask_dilate_offset,
            );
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

    if !lama_targets.is_empty() {
        let inpainter = get_inpainter()?;
        let lama_mask = build_inpaint_mask(
            job.raw_rgb.width,
            job.raw_rgb.height,
            &lama_targets,
            job.rle_map,
            job.mask_dilate_offset,
        );
        if has_existing_clean {
            inpaint_local_crop(&mut base_rgb, job.raw_rgb, &lama_mask, locked_mask.as_ref(), &lama_targets, inpainter.as_ref())?;
        } else {
            let mut lama_input = base_rgb.clone();
            let mut effective_mask = lama_mask.clone();
            for (idx, mv) in effective_mask.data.iter_mut().enumerate() {
                let locked = locked_mask.as_ref().is_some_and(|lm| lm.data[idx] > 127);
                if locked {
                    *mv = 0;
                } else if *mv > 127 {
                    let p = idx * 3;
                    lama_input.rgb[p..p + 3].copy_from_slice(&job.raw_rgb.rgb[p..p + 3]);
                }
            }
            let repaired = inpainter.inpaint(&lama_input, &effective_mask)?;
            let expected_len = (job.raw_rgb.width as usize) * (job.raw_rgb.height as usize) * 3;
            if repaired.width != job.raw_rgb.width
                || repaired.height != job.raw_rgb.height
                || repaired.rgb.len() != expected_len
            {
                return Err(AppError::Validation(format!(
                    "擦除引擎输出尺寸 ({}x{}) 与原图 ({}x{}) 不一致",
                    repaired.width, repaired.height, job.raw_rgb.width, job.raw_rgb.height
                )));
            }
            for (idx, &mv) in effective_mask.data.iter().enumerate() {
                if mv > 127 {
                    let p = idx * 3;
                    base_rgb.rgb[p..p + 3].copy_from_slice(&repaired.rgb[p..p + 3]);
                }
            }
        }
    }

    save_clean_png_atomic(db, job.book_id, job.page_id, &base_rgb)?;
    Ok(clean_rel)
}

fn inpaint_local_crop(
    base_rgb: &mut ImageBuffer,
    raw_rgb: &ImageBuffer,
    lama_mask: &MaskBuffer,
    locked_mask: Option<&MaskBuffer>,
    targets: &[&RegionItem],
    inpainter: &dyn InpaintEngine,
) -> AppResult<()> {
    let (w, h, pad) = (raw_rgb.width, raw_rgb.height, 96u32);
    if w == 0 || h == 0 || targets.is_empty() { return Ok(()); }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    for r in targets {
        let bx = if r.bbox_x.is_finite() { r.bbox_x.clamp(0.0, 1.0) } else { 0.0 };
        let by = if r.bbox_y.is_finite() { r.bbox_y.clamp(0.0, 1.0) } else { 0.0 };
        let bw = if r.bbox_w.is_finite() { r.bbox_w.clamp(0.0, 1.0) } else { 0.0 };
        let bh = if r.bbox_h.is_finite() { r.bbox_h.clamp(0.0, 1.0) } else { 0.0 };
        min_x = min_x.min(((bx as f32 * w as f32).floor() as u32).saturating_sub(pad));
        min_y = min_y.min(((by as f32 * h as f32).floor() as u32).saturating_sub(pad));
        max_x = max_x.max((((bx + bw) as f32 * w as f32).ceil() as u32).saturating_add(pad).min(w));
        max_y = max_y.max((((by + bh) as f32 * h as f32).ceil() as u32).saturating_add(pad).min(h));
    }
    let min_x = min_x.min(w.saturating_sub(1));
    let min_y = min_y.min(h.saturating_sub(1));
    let cw = max_x.saturating_sub(min_x).max(16).min(w.saturating_sub(min_x));
    let ch = max_y.saturating_sub(min_y).max(16).min(h.saturating_sub(min_y));
    if cw == 0 || ch == 0 { return Ok(()); }

    let mut crop_rgb = vec![0u8; (cw * ch * 3) as usize];
    let mut crop_mask = vec![0u8; (cw * ch) as usize];
    for dy in 0..ch {
        for dx in 0..cw {
            let page_idx = ((min_y + dy) * w + (min_x + dx)) as usize;
            let local_idx = (dy * cw + dx) as usize;
            let is_locked = locked_mask.is_some_and(|lm| lm.data[page_idx] > 127);
            let is_target = !is_locked && lama_mask.data[page_idx] > 127;
            let src_buf = if is_target { &raw_rgb.rgb } else { &base_rgb.rgb };
            crop_rgb[local_idx * 3..local_idx * 3 + 3].copy_from_slice(&src_buf[page_idx * 3..page_idx * 3 + 3]);
            crop_mask[local_idx] = if is_target { 255 } else { 0 };
        }
    }

    let repaired = inpainter.inpaint(
        &ImageBuffer { width: cw, height: ch, rgb: crop_rgb },
        &MaskBuffer { width: cw, height: ch, data: crop_mask.clone() },
    )?;
    let expected_len = (cw as usize) * (ch as usize) * 3;
    if repaired.width != cw || repaired.height != ch || repaired.rgb.len() != expected_len {
        return Err(AppError::Validation(format!(
            "局部擦除引擎输出尺寸 ({}x{}) 与裁剪区 ({cw}x{ch}) 不一致",
            repaired.width, repaired.height
        )));
    }
    for dy in 0..ch {
        for dx in 0..cw {
            let local_idx = (dy * cw + dx) as usize;
            let page_idx = ((min_y + dy) * w + (min_x + dx)) as usize;
            let is_locked = locked_mask.is_some_and(|lm| lm.data[page_idx] > 127);
            if !is_locked && crop_mask[local_idx] > 127 {
                base_rgb.rgb[page_idx * 3..page_idx * 3 + 3].copy_from_slice(&repaired.rgb[local_idx * 3..local_idx * 3 + 3]);
            }
        }
    }
    Ok(())
}

pub(crate) fn save_clean_png_atomic(
    db: &DbManager,
    book_id: &str,
    page_id: &str,
    buf: &ImageBuffer,
) -> AppResult<()> {
    // 与删章节 / 删书共用同一把来源提交锁：删方在这把锁内读完路径、删完库行与文件，
    // 这里在同一把锁内先确认页还在再落盘，两边不会交错出「库行已删、文件后来才写出」的孤儿底图（N2）
    let _guard = db.lock_source_commit();
    let page_alive = db.read(|conn| {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND book_id = ?2)",
            rusqlite::params![page_id, book_id],
            |r| r.get::<_, bool>(0),
        )?)
    })?;
    if !page_alive {
        return Err(AppError::Validation("页面已被删除，放弃写入擦除底图".to_string()));
    }
    let dest = db.checked_clean_target(book_id, page_id)?;
    let img = RgbImage::from_raw(buf.width, buf.height, buf.rgb.clone())
        .ok_or_else(|| AppError::Validation("保存擦除图像缓冲区尺寸无效".to_string()))?;
    let parent = dest.parent().ok_or_else(|| AppError::Validation("缓存路径无父目录".into()))?;
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("clean");
    let tmp = parent.join(format!(".{stem}.{}.tmp.png", uuid::Uuid::new_v4()));
    if let Err(e) = img.save(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Validation(format!("保存擦除底图失败: {e}")));
    }
    if let Err(e) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Validation(format!("原子替换擦除底图失败: {e}")));
    }
    Ok(())
}
