use super::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};
use crate::ai::{traits::ImageBuffer, translate::encode_vlm_preview_jpeg};
use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};
use std::sync::Arc;

pub fn batches(rows: &[&RegionItem], image: Option<&ImageBuffer>) -> Vec<std::ops::Range<usize>> {
    let mut out = vec![];
    let mut start = 0;
    while start < rows.len() {
        let (mut lo, mut hi) = (1.0_f64, 0.0_f64);
        let mut count = 0;
        let mut end = start;
        // 单批至少保留相邻对白。密集小字或异常字符只在目标集中时缩小取景。
        let mut difficult = false;
        for r in &rows[start..] {
            lo = lo.min(r.bbox_y);
            hi = hi.max(r.bbox_y + r.bbox_h);
            difficult |= needs_detail(r);
            count += r.source_text.chars().count() + r.translated_text.chars().count();
            if end > start
                && (count > 2400 || (image.is_some() && difficult && end - start >= 8)
                    || image.is_some_and(|im| {
                        im.height > im.width.saturating_mul(3)
                            && r.panel_index.is_some()
                            && rows[end - 1].panel_index != r.panel_index
                            && (hi - lo) * im.height as f64 > 1.1 * im.width as f64
                    })
                    || end - start >= 36
                    || image.is_some_and(|im| {
                        im.height > im.width.saturating_mul(3) && (hi - lo) * im.height as f64 > 1.65 * im.width as f64
                    }))
            {
                break;
            }
            end += 1;
        }
        out.push(start..end);
        start = end;
    }
    out
}

fn needs_detail(r: &RegionItem) -> bool {
    r.source_text.contains('�') || r.source_text.chars().count() >= 70
        || r.bbox_w.min(r.bbox_h) < 0.035 || !r.in_bubble
}

pub async fn preview(raw: &Arc<ImageBuffer>, rows: &[&RegionItem], indices: &[usize]) -> AppResult<String> {
    let mut labels: Vec<_> = rows
        .iter()
        .zip(indices)
        .map(|(r, &index)| VlmBoxLabel {
            index,
            bbox: [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32],
        })
        .collect();
    let rows_len = rows.len();
    let detail = rows.iter().any(|r| needs_detail(r));
    let raw = raw.clone();
    tokio::task::spawn_blocking(move || {
        let invalid = || AppError::Validation("无法生成带编号预览图，请检查图片和气泡位置".into());
        let (w, h) = (raw.width, raw.height);
        if w == 0
            || h == 0
            || labels.len() != rows_len
            || raw.rgb.len() != w as usize * h as usize * 3
            || labels.is_empty()
        {
            return Err(invalid());
        }
        let (mut x, mut y, mut right, mut bottom) = (w, h, 0, 0);
        for l in &labels {
            let [a, b, c, d] = l.bbox;
            x = x.min((a * w as f32) as u32);
            y = y.min((b * h as f32) as u32);
            right = right.max(((a + c) * w as f32).ceil() as u32);
            bottom = bottom.max(((b + d) * h as f32).ceil() as u32);
        }
        if x >= w || y >= h || right <= x || bottom <= y {
            return Err(invalid());
        }
        let local = (labels.len() == 1 && (right - x) < w / 3 && (bottom - y) < h / 3)
            || (detail && w.max(h) > 1024 && right - x < w / 2 && bottom - y < h / 2);
        let pad = if local { (w / 4).max(96) } else { w / 5 };
        if local {
            x = x.saturating_sub(pad);
            right = right.saturating_add(pad).min(w);
        } else {
            x = 0;
            right = w;
        }
        if local || h > w.saturating_mul(3) {
            y = y.saturating_sub(pad);
            bottom = bottom.saturating_add(pad).min(h);
        } else {
            y = 0;
            bottom = h;
        }
        let (cw, ch) = (right - x, bottom - y);
        let mut rgb = Vec::with_capacity(cw as usize * ch as usize * 3);
        for row in y..bottom {
            let start = (row as usize * w as usize + x as usize) * 3;
            rgb.extend_from_slice(&raw.rgb[start..start + cw as usize * 3]);
        }
        let mut img = image::RgbImage::from_raw(cw, ch, rgb).ok_or_else(invalid)?;
        if cw.max(ch) > 1024 {
            let ratio = 1024. / cw.max(ch) as f32;
            img = image::imageops::resize(
                &img,
                ((cw as f32 * ratio).round() as u32).max(1),
                ((ch as f32 * ratio).round() as u32).max(1),
                image::imageops::FilterType::Triangle,
            );
        }
        for l in &mut labels {
            let [a, b, c, d] = l.bbox;
            l.bbox = [
                (a * w as f32 - x as f32) / cw as f32,
                (b * h as f32 - y as f32) / ch as f32,
                c * w as f32 / cw as f32,
                d * h as f32 / ch as f32,
            ];
        }
        let buf = ImageBuffer {
            width: img.width(),
            height: img.height(),
            rgb: img.into_raw(),
        };
        encode_vlm_preview_jpeg(&render_numbered_boxes(&buf, &labels).ok_or_else(invalid)?)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}
