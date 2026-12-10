use crate::ai::traits::ImageBuffer;

#[derive(Debug, Clone)]
pub struct RegionColorSample {
    pub text_color: String,
    pub stroke_color: Option<String>,
    pub bg_color: Option<String>,
    pub font_size: f64,
    pub writing_mode: String,
    pub outer_ring_low_variance: bool,
}

fn to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn luma(rgb: [u8; 3]) -> f32 {
    0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32
}

/// Rust 原生像素聚类采样每个气泡的文字色、描边色、底色、外环方差与初始排版估算
pub fn analyze_region_style(page: &ImageBuffer, bbox: [f32; 4], lang_hint: &str) -> RegionColorSample {
    let x0 = ((bbox[0] * page.width as f32).floor() as u32).min(page.width.saturating_sub(1));
    let y0 = ((bbox[1] * page.height as f32).floor() as u32).min(page.height.saturating_sub(1));
    let bw = ((bbox[2] * page.width as f32).ceil() as u32).max(4).min(page.width - x0);
    let bh = ((bbox[3] * page.height as f32).ceil() as u32).max(4).min(page.height - y0);

    let mut ring_pixels = Vec::new();
    let mut inner_pixels = Vec::new();
    let step_x = (bw / 32).max(1);
    let step_y = (bh / 32).max(1);

    for dy in (0..bh).step_by(step_y as usize) {
        for dx in (0..bw).step_by(step_x as usize) {
            let px = x0 + dx;
            let py = y0 + dy;
            let idx = ((py * page.width + px) * 3) as usize;
            if idx + 2 >= page.rgb.len() {
                continue;
            }
            let rgb = [page.rgb[idx], page.rgb[idx + 1], page.rgb[idx + 2]];
            let on_border = dx <= bw / 8 || dx >= bw * 7 / 8 || dy <= bh / 8 || dy >= bh * 7 / 8;
            if on_border {
                ring_pixels.push(rgb);
            } else {
                inner_pixels.push(rgb);
            }
        }
    }

    if inner_pixels.is_empty() {
        inner_pixels = ring_pixels.clone();
    }

    let bg_rgb = median_rgb(&ring_pixels).unwrap_or([255, 255, 255]);
    let ring_var = luma_variance(&ring_pixels);
    let bg_luma = luma(bg_rgb);

    // 与背景色欧氏距离最显著的像素群作为文字主体颜色
    let mut fg_candidates: Vec<[u8; 3]> = inner_pixels
        .iter()
        .copied()
        .filter(|p| color_dist(*p, bg_rgb) > 48.0)
        .collect();
    if fg_candidates.is_empty() {
        fg_candidates.push(if bg_luma > 128.0 { [0, 0, 0] } else { [255, 255, 255] });
    }
    let text_rgb = median_rgb(&fg_candidates).unwrap_or([0, 0, 0]);

    // 从介于文字色与背景色之间的抗锯齿/描边过渡像素真实中位采样，避免亮度阈值硬编码
    let fg_bg_dist = color_dist(text_rgb, bg_rgb);
    let stroke_rgb = if fg_bg_dist > 100.0 {
        let mid_pixels: Vec<[u8; 3]> = inner_pixels
            .iter()
            .copied()
            .filter(|p| {
                let db = color_dist(*p, bg_rgb);
                let dt = color_dist(*p, text_rgb);
                db > 28.0 && db < fg_bg_dist * 0.65 && dt > 28.0 && dt < fg_bg_dist * 0.75
            })
            .collect();
        if mid_pixels.len() >= 3 {
            median_rgb(&mid_pixels)
        } else {
            None
        }
    } else {
        None
    };

    let writing_mode = if lang_hint == "ko" || (bw as f32 > bh as f32 * 1.15) {
        "horizontal"
    } else {
        "vertical"
    };
    let short_side = bw.min(bh) as f64;
    let page_short = page.width.min(page.height).max(400) as f64;
    let max_fs = (page_short * 0.06).clamp(36.0, 96.0);
    let font_size = (short_side * 0.28).clamp(13.0, max_fs).round();

    RegionColorSample {
        text_color: to_hex(text_rgb),
        stroke_color: stroke_rgb.map(to_hex),
        bg_color: Some(to_hex(bg_rgb)),
        font_size,
        writing_mode: writing_mode.to_string(),
        outer_ring_low_variance: !ring_pixels.is_empty() && ring_var < 95.0,
    }
}

fn color_dist(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    (dr * dr + dg * dg + db * db).sqrt()
}

fn luma_variance(pixels: &[[u8; 3]]) -> f32 {
    if pixels.is_empty() {
        return f32::MAX;
    }
    let mean = pixels.iter().map(|p| luma(*p)).sum::<f32>() / pixels.len() as f32;
    pixels
        .iter()
        .map(|p| {
            let d = luma(*p) - mean;
            d * d
        })
        .sum::<f32>()
        / pixels.len() as f32
}

fn median_rgb(pixels: &[[u8; 3]]) -> Option<[u8; 3]> {
    if pixels.is_empty() {
        return None;
    }
    let mut rs: Vec<u8> = pixels.iter().map(|p| p[0]).collect();
    let mut gs: Vec<u8> = pixels.iter().map(|p| p[1]).collect();
    let mut bs: Vec<u8> = pixels.iter().map(|p| p[2]).collect();
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let mid = pixels.len() / 2;
    Some([rs[mid], gs[mid], bs[mid]])
}
