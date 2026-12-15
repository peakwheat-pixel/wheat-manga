use super::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};
use crate::ai::{traits::ImageBuffer, translate::encode_vlm_preview_jpeg};
use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};
use std::sync::Arc;

pub fn order_for_vision<'a>(
    rows: &[&'a RegionItem],
    indices: &[usize],
    image: Option<&ImageBuffer>,
) -> (Vec<&'a RegionItem>, Vec<usize>) {
    if image.is_some_and(|im| im.height > im.width.saturating_mul(2)) && rows.len() == indices.len() {
        let mut pairs: Vec<_> = rows.iter().copied().zip(indices.iter().copied()).collect();
        pairs.sort_by(|(a, _), (b, _)| {
            a.bbox_y.total_cmp(&b.bbox_y).then_with(|| a.bbox_x.total_cmp(&b.bbox_x))
        });
        return pairs.into_iter().unzip();
    }
    (rows.to_vec(), indices.to_vec())
}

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
                        im.height > im.width.saturating_mul(2)
                            && r.panel_index.is_some()
                            && rows[end - 1].panel_index != r.panel_index
                            && (hi - lo) * im.height as f64 > 1.1 * im.width as f64
                    })
                    || end - start >= 36
                    || image.is_some_and(|im| {
                        im.height > im.width.saturating_mul(2) && (hi - lo) * im.height as f64 > 1.5 * im.width as f64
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
        if local || h > w.saturating_mul(2) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_region(id: &str, y: f64, h: f64) -> RegionItem {
        RegionItem {
            id: id.into(), page_id: "p1".into(), sort_order: 0, panel_index: Some(0),
            bbox_x: 0.1, bbox_y: y, bbox_w: 0.3, bbox_h: h, polygon_json: None,
            in_bubble: true, is_sfx: false,
            source_text: "hello".into(), translated_text: "你好".into(),
            font_family: None, font_size: Some(16.0), writing_mode: "horizontal".into(),
            text_color: "#000000".into(), stroke_color: None, bg_color: Some("#ffffff".into()),
            stroke_width: 0.0, rotation: 0.0, line_height: 1.2, letter_spacing: 0.0,
            text_align: "center".into(), style_json: "{}".into(), inpaint_mode: "auto".into(),
            translation_locked: false, inpaint_locked: false, region_locked: false,
            manual_edited: false, updated_at: String::new(),
        }
    }

    #[test]
    fn moderate_webtoon_aspect_triggers_batch_split() {
        let img = ImageBuffer { width: 800, height: 2200, rgb: vec![] };
        let r1 = dummy_region("r1", 0.05, 0.08);
        let r2 = dummy_region("r2", 0.72, 0.08);
        let rows = [&r1, &r2];
        let split = batches(&rows, Some(&img));
        assert_eq!(split, vec![0..1, 1..2]);
    }

    #[test]
    fn webtoon_orders_mixed_y_before_batching_and_keeps_indices() {
        let img = ImageBuffer { width: 800, height: 2200, rgb: vec![] };
        let r_bot1 = dummy_region("b1", 0.80, 0.06);
        let r_bot2 = dummy_region("b2", 0.90, 0.06);
        let r_top = dummy_region("t0", 0.15, 0.06);
        let rows = [&r_bot1, &r_bot2, &r_top];
        let indices = [0, 1, 2];
        let (ordered_rows, ordered_ids) = order_for_vision(&rows, &indices, Some(&img));
        assert_eq!(ordered_ids, vec![2, 0, 1]);
        assert_eq!(batches(&ordered_rows, Some(&img)), vec![0..1, 1..3]);
    }
}
