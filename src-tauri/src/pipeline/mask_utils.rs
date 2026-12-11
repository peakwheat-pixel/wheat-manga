use std::collections::HashMap;

use crate::ai::detector_post::{decode_rle_mask_buffer, decode_rle_to_mask, split_mask_rle};
use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};
use crate::pipeline::mask_morph::{
    adaptive_inpaint_dilate_px, close_disk_mask, dilate_disk_mask, erode_disk_mask,
};

pub use crate::pipeline::inpaint_crop::{run_page_inpaint, run_page_inpaint_filtered, PageInpaintJob};

pub fn decode_rgb_image(bytes: &[u8]) -> AppResult<ImageBuffer> {
    let head = std::str::from_utf8(&bytes[..bytes.len().min(64)]).unwrap_or("");
    if head.trim_start().starts_with("<svg") || head.trim_start().starts_with("<?xml") {
        return Err(AppError::Validation(
            "当前 PDF 页面为矢量占位图且不含位图流，暂不支持直接像素擦除/识别".to_string(),
        ));
    }
    let dyn_img = crate::media::image_limits::decode_bounded(bytes)
        .map_err(|e| AppError::Validation(format!("图像解码失败: {e}")))?;
    let rgb = dyn_img.to_rgb8();
    let (width, height) = rgb.dimensions();
    Ok(ImageBuffer {
        width,
        height,
        rgb: rgb.into_raw(),
    })
}

pub fn crop_region_rgb(page: &ImageBuffer, bbox: [f32; 4], pad_px: u32) -> ImageBuffer {
    let bx = if bbox[0].is_finite() { bbox[0].clamp(0.0, 1.0) } else { 0.0 };
    let by = if bbox[1].is_finite() { bbox[1].clamp(0.0, 1.0) } else { 0.0 };
    let bw = if bbox[2].is_finite() { bbox[2].clamp(0.0, 1.0) } else { 0.0 };
    let bh = if bbox[3].is_finite() { bbox[3].clamp(0.0, 1.0) } else { 0.0 };
    let x0 = ((bx * page.width as f32).floor() as u32).saturating_sub(pad_px).min(page.width.saturating_sub(1));
    let y0 = ((by * page.height as f32).floor() as u32).saturating_sub(pad_px).min(page.height.saturating_sub(1));
    let x1 = (((bx + bw) * page.width as f32).ceil() as u32).saturating_add(pad_px).min(page.width);
    let y1 = (((by + bh) * page.height as f32).ceil() as u32).saturating_add(pad_px).min(page.height);
    let cw = x1.saturating_sub(x0).max(1).min(page.width.saturating_sub(x0).max(1));
    let ch = y1.saturating_sub(y0).max(1).min(page.height.saturating_sub(y0).max(1));

    let mut out = vec![0u8; (cw * ch * 3) as usize];
    for dy in 0..ch {
        let src_start = (((y0 + dy) * page.width + x0) * 3) as usize;
        let len = (cw * 3) as usize;
        let dst_start = (dy * cw * 3) as usize;
        if src_start + len <= page.rgb.len() {
            out[dst_start..dst_start + len].copy_from_slice(&page.rgb[src_start..src_start + len]);
        }
    }
    ImageBuffer {
        width: cw,
        height: ch,
        rgb: out,
    }
}

/// 优先消费检测直传 mask_rle，否则回退多边形/矩形膨胀生成页面掩膜
pub fn build_region_mask(
    width: u32,
    height: u32,
    regions: &[&RegionItem],
    rle_map: Option<&HashMap<String, Vec<u8>>>,
    dilate_px: u32,
) -> MaskBuffer {
    let mut data = vec![0u8; (width * height) as usize];
    let dilate_f = dilate_px as f32;
    let wf = width.max(1) as f32;
    let hf = height.max(1) as f32;
    for r in regions {
        if let Some(rle) = rle_map.and_then(|m| m.get(&r.id)) {
            if decode_rle_to_mask(rle, width, height, dilate_px, &mut data) {
                continue;
            }
        }
        let x0 = ((r.bbox_x as f32 * wf).floor() as i32 - dilate_px as i32).max(0) as u32;
        let y0 = ((r.bbox_y as f32 * hf).floor() as i32 - dilate_px as i32).max(0) as u32;
        let x1 = (((r.bbox_x + r.bbox_w) as f32 * wf).ceil() as u32 + dilate_px).min(width);
        let y1 = (((r.bbox_y + r.bbox_h) as f32 * hf).ceil() as u32 + dilate_px).min(height);

        let poly_px: Option<Vec<[f32; 2]>> = r
            .polygon_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<Vec<[f32; 2]>>(s).ok())
            .filter(|v| v.len() >= 3)
            .map(|pts| pts.into_iter().map(|p| [p[0] * wf, p[1] * hf]).collect());

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let inside = match &poly_px {
                    Some(pts) => point_in_poly_or_edge_dilate(px, py, pts, dilate_f),
                    None => true,
                };
                if inside {
                    data[(y * width + x) as usize] = 255;
                }
            }
        }
    }
    MaskBuffer { width, height, data }
}

/// 分层自适应擦除掩膜生成：`core` 保底必擦 + `wide & safe_bubble` 防穿帮膨胀，兼顾 RLE 持久化恢复
pub fn build_inpaint_mask(
    width: u32,
    height: u32,
    regions: &[&RegionItem],
    rle_map: Option<&HashMap<String, Vec<u8>>>,
    dilate_offset: i32,
) -> MaskBuffer {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || regions.is_empty() {
        return MaskBuffer { width, height, data: vec![0u8; w * h] };
    }
    let wide_r = adaptive_inpaint_dilate_px(width, height, dilate_offset);
    let core_min = if width.min(height) >= 400 { 4 } else { 2 };
    let core_r = (wide_r / 3).max(core_min).min(wide_r);

    let mut core_raw = vec![0u8; w * h];
    let mut free_raw = vec![0u8; w * h];
    let mut has_free = false;
    let mut bubble_clipped: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();

    for r in regions {
        let saved_rle;
        let rle_opt = if let Some(v) = rle_map.and_then(|m| m.get(&r.id)) {
            Some(v.as_slice())
        } else {
            saved_rle = style_mask_rle_bytes(&r.style_json);
            saved_rle.as_deref()
        };
        if let Some(rle) = rle_opt {
            let (t_rle, b_rle_opt) = split_mask_rle(rle);
            if let Some(text_mask) = decode_rle_mask_buffer(t_rle, width, height) {
                or_mask_into(&mut core_raw, &text_mask);
                if let Some(b_rle) = b_rle_opt.filter(|_| r.in_bubble) {
                    if let Some(bubble_mask) = decode_rle_mask_buffer(b_rle, width, height) {
                        bubble_clipped.push((text_mask, bubble_mask));
                        continue;
                    }
                }
                or_mask_into(&mut free_raw, &text_mask);
                has_free = true;
                continue;
            }
        }
        rasterize_region_interior(r, width, height, &mut core_raw, &mut free_raw);
        has_free = true;
    }

    let mut data = dilate_disk_mask(&core_raw, w, h, core_r);
    if has_free {
        let wide_free = dilate_disk_mask(&free_raw, w, h, wide_r);
        or_mask_into(&mut data, &wide_free);
    }
    for (t_mask, b_mask) in bubble_clipped {
        apply_bubble_safe_wide(width, height, &t_mask, &b_mask, wide_r, &mut data);
    }
    MaskBuffer { width, height, data }
}

fn style_mask_rle_bytes(style_json: &str) -> Option<Vec<u8>> {
    serde_json::from_str::<serde_json::Value>(style_json)
        .ok()
        .and_then(|v| v.get("mask_rle").and_then(|s| s.as_str()).map(|s| s.as_bytes().to_vec()))
}

fn or_mask_into(dst: &mut [u8], src: &[u8]) {
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        if s > 0 { *d = 255; }
    }
}

fn rasterize_region_interior(r: &RegionItem, w: u32, h: u32, core: &mut [u8], free: &mut [u8]) {
    let (wf, hf) = (w.max(1) as f32, h.max(1) as f32);
    let x0 = ((r.bbox_x as f32 * wf).floor() as i32).max(0) as u32;
    let y0 = ((r.bbox_y as f32 * hf).floor() as i32).max(0) as u32;
    let x1 = (((r.bbox_x + r.bbox_w) as f32 * wf).ceil() as u32).min(w);
    let y1 = (((r.bbox_y + r.bbox_h) as f32 * hf).ceil() as u32).min(h);
    let poly_px: Option<Vec<[f32; 2]>> = r
        .polygon_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Vec<[f32; 2]>>(s).ok())
        .filter(|v| v.len() >= 3)
        .map(|pts| pts.into_iter().map(|p| [p[0] * wf, p[1] * hf]).collect());

    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            if poly_px.as_ref().is_none_or(|pts| point_in_poly_or_edge_dilate(px, py, pts, 0.0)) {
                let idx = (y * w + x) as usize;
                core[idx] = 255;
                free[idx] = 255;
            }
        }
    }
}

fn apply_bubble_safe_wide(
    w: u32,
    h: u32,
    text_mask: &[u8],
    bubble_mask: &[u8],
    wide_r: u32,
    dst: &mut [u8],
) {
    let (wu, hu) = (w as usize, h as usize);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (wu, hu, 0usize, 0usize);
    for y in 0..hu {
        let row = y * wu;
        for x in 0..wu {
            if text_mask[row + x] > 0 || bubble_mask[row + x] > 0 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x > max_x || min_y > max_y { return; }
    let pad = (wide_r as usize) + 6;
    let rx0 = min_x.saturating_sub(pad);
    let ry0 = min_y.saturating_sub(pad);
    let rx1 = (max_x + 1 + pad).min(wu);
    let ry1 = (max_y + 1 + pad).min(hu);
    let (rw, rh) = (rx1 - rx0, ry1 - ry0);
    let mut t_roi = vec![0u8; rw * rh];
    let mut b_roi = vec![0u8; rw * rh];
    for dy in 0..rh {
        let s_off = (ry0 + dy) * wu + rx0;
        let d_off = dy * rw;
        t_roi[d_off..d_off + rw].copy_from_slice(&text_mask[s_off..s_off + rw]);
        b_roi[d_off..d_off + rw].copy_from_slice(&bubble_mask[s_off..s_off + rw]);
    }
    let wide_roi = dilate_disk_mask(&t_roi, rw, rh, wide_r);
    let closed_b = close_disk_mask(&b_roi, rw, rh, 3);
    let safe_b = erode_disk_mask(&closed_b, rw, rh, 2);
    for dy in 0..rh {
        let d_off = dy * rw;
        let p_off = (ry0 + dy) * wu + rx0;
        for dx in 0..rw {
            if wide_roi[d_off + dx] > 0 && safe_b[d_off + dx] > 0 {
                dst[p_off + dx] = 255;
            }
        }
    }
}

fn dist_sq_point_to_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return (px - ax).powi(2) + (py - ay).powi(2);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = ax + t * dx;
    let proj_y = ay + t * dy;
    (px - proj_x).powi(2) + (py - proj_y).powi(2)
}

fn point_in_poly_or_edge_dilate(px: f32, py: f32, pts: &[[f32; 2]], dilate_px: f32) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    let r_sq = dilate_px * dilate_px;
    for i in 0..pts.len() {
        let (ax, ay) = (pts[i][0], pts[i][1]);
        let (bx, by) = (pts[j][0], pts[j][1]);
        if ((ay > py) != (by > py)) && (px < (bx - ax) * (py - ay) / (by - ay + 1e-9) + ax) {
            inside = !inside;
        }
        if dist_sq_point_to_seg(px, py, ax, ay, bx, by) <= r_sq {
            return true;
        }
        j = i;
    }
    inside
}

pub fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let h = hex.trim().trim_start_matches('#');
    if h.is_ascii() && h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(255);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(255);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(255);
        return [r, g, b];
    }
    [255, 255, 255]
}
