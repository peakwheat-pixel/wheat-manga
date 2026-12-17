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

fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    let clean = hex.trim().strip_prefix('#')?;
    if clean.len() != 6 || !clean.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some([r, g, b])
}

fn luma(rgb: [u8; 3]) -> f32 {
    0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32
}

fn chroma(rgb: [u8; 3]) -> u8 {
    rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2])
}

/// 方案 A：将中性灰/近黑（含 JPEG 轻微偏色暗黑）归一化为纯黑，同时保护深底上的反白/浅灰字
pub(crate) fn is_near_black_or_gray(rgb: [u8; 3], bg_luma: Option<f32>) -> bool {
    let c = chroma(rgb);
    let l = luma(rgb);
    match bg_luma {
        Some(bl) if bl >= 145.0 => {
            ((c <= 28 && l + 35.0 <= bl) || (l <= 80.0 && c <= 38)) && l <= 225.0
        }
        Some(_) => l <= 95.0 && c <= 38,
        None => (c <= 28 && l <= 165.0) || (l <= 80.0 && c <= 38),
    }
}

pub(crate) fn normalize_sampled_text_hex(text_hex: &str, bg_hex: Option<&str>) -> String {
    let Some(rgb) = parse_hex(text_hex) else {
        return text_hex.to_string();
    };
    let bg_l = bg_hex.and_then(parse_hex).map(luma);
    if is_near_black_or_gray(rgb, bg_l) {
        "#000000".to_string()
    } else {
        text_hex.to_string()
    }
}

/// 判定候选像素是否偏离「文字色-背景色」线性混合线段（过滤 1px 抗锯齿灰边）
fn dist_to_segment(p: [u8; 3], a: [u8; 3], b: [u8; 3]) -> f32 {
    let ab = [
        b[0] as f32 - a[0] as f32,
        b[1] as f32 - a[1] as f32,
        b[2] as f32 - a[2] as f32,
    ];
    let ap = [
        p[0] as f32 - a[0] as f32,
        p[1] as f32 - a[1] as f32,
        p[2] as f32 - a[2] as f32,
    ];
    let ab_len_sq = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
    if ab_len_sq <= 1e-3 {
        return color_dist(p, a);
    }
    let t = ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / ab_len_sq).clamp(0.0, 1.0);
    let proj = [
        a[0] as f32 + t * ab[0],
        a[1] as f32 + t * ab[1],
        a[2] as f32 + t * ab[2],
    ];
    let dx = p[0] as f32 - proj[0];
    let dy = p[1] as f32 - proj[1];
    let dz = p[2] as f32 - proj[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Rust 原生像素聚类采样每个气泡的文字色、描边色、底色、外环方差与初始排版估算
pub fn analyze_region_style(page: &ImageBuffer, bbox: [f32; 4], lang_hint: &str) -> RegionColorSample {
    let x0 = ((bbox[0] * page.width as f32).floor() as u32).min(page.width.saturating_sub(1));
    let y0 = ((bbox[1] * page.height as f32).floor() as u32).min(page.height.saturating_sub(1));
    let bw = ((bbox[2] * page.width as f32).ceil() as u32).max(4).min(page.width - x0);
    let bh = ((bbox[3] * page.height as f32).ceil() as u32).max(4).min(page.height - y0);

    let mut ring_pixels = Vec::new();
    let mut inner_pixels = Vec::new();
    let step_x = (bw / 64).max(1);
    let step_y = (bh / 64).max(1);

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

    // 按距背景色差排序后仅保留核心笔画像素（Top 45%），消除细笔画抗锯齿灰边拉偏
    let mut fg_with_dist: Vec<(f32, [u8; 3])> = inner_pixels
        .iter()
        .copied()
        .filter_map(|p| {
            let d = color_dist(p, bg_rgb);
            (d > 48.0).then_some((d, p))
        })
        .collect();
    let raw_text_rgb = if fg_with_dist.is_empty() {
        if bg_luma > 128.0 { [0, 0, 0] } else { [255, 255, 255] }
    } else {
        fg_with_dist.sort_by(|a, b| b.0.total_cmp(&a.0));
        let core_len = ((fg_with_dist.len() as f32 * 0.45).ceil() as usize).clamp(1, fg_with_dist.len());
        let core_pixels: Vec<[u8; 3]> = fg_with_dist[..core_len].iter().map(|(_, p)| *p).collect();
        median_rgb(&core_pixels).unwrap_or([0, 0, 0])
    };

    let snapped_black = is_near_black_or_gray(raw_text_rgb, Some(bg_luma));
    let text_rgb = if snapped_black { [0, 0, 0] } else { raw_text_rgb };

    // 方案 1：近黑/灰字或抗锯齿过渡带不误采描边（返回 None 交给全局默认白边）；
    // 仅当存在明确偏离文字-背景混合线段的独立彩色硬描边簇时才保留
    let fg_bg_dist = color_dist(raw_text_rgb, bg_rgb);
    let stroke_rgb = if !snapped_black && fg_bg_dist > 90.0 {
        let outline_pixels: Vec<[u8; 3]> = inner_pixels
            .iter()
            .copied()
            .filter(|p| {
                color_dist(*p, bg_rgb) > 36.0
                    && color_dist(*p, raw_text_rgb) > 36.0
                    && dist_to_segment(*p, raw_text_rgb, bg_rgb) > 32.0
            })
            .collect();
        if outline_pixels.len() >= 12 {
            median_rgb(&outline_pixels)
        } else {
            None
        }
    } else {
        None
    };

    let writing_mode = if matches!(lang_hint, "ko" | "en") || (bw as f32 > bh as f32 * 1.15) {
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
