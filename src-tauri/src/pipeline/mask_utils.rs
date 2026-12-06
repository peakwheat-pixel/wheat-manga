use std::collections::HashMap;

use crate::ai::detector_post::decode_rle_to_mask;
use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};

pub use crate::pipeline::inpaint_crop::{run_page_inpaint, run_page_inpaint_filtered, PageInpaintJob};

pub fn decode_rgb_image(bytes: &[u8]) -> AppResult<ImageBuffer> {
    let head = std::str::from_utf8(&bytes[..bytes.len().min(64)]).unwrap_or("");
    if head.trim_start().starts_with("<svg") || head.trim_start().starts_with("<?xml") {
        return Err(AppError::Validation(
            "当前 PDF 页面为矢量占位图且不含位图流，暂不支持直接像素擦除/识别".to_string(),
        ));
    }
    let dyn_img = image::load_from_memory(bytes)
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
