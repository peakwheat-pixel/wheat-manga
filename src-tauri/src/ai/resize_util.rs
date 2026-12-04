use image::RgbImage;

fn build_aa_taps(in_len: u32, out_len: u32) -> Vec<(usize, Vec<f32>)> {
    let scale = in_len.max(1) as f64 / out_len.max(1) as f64;
    let support = scale.max(1.0);
    let max_idx = in_len.saturating_sub(1) as isize;
    (0..out_len)
        .map(|j| {
            let center = (j as f64 + 0.5) * scale - 0.5;
            let start = ((center - support).floor() as isize).max(0);
            let end = ((center + support).ceil() as isize).min(max_idx);
            let mut weights = Vec::with_capacity((end - start + 1).max(1) as usize);
            let mut sum = 0.0_f64;
            for i in start..=end {
                let w = (1.0 - (center - i as f64).abs() / support).max(0.0);
                weights.push(w);
                sum += w;
            }
            let inv = if sum > 1e-12 { 1.0 / sum } else { 1.0 };
            (start as usize, weights.into_iter().map(|w| (w * inv) as f32).collect())
        })
        .collect()
}

/// 与 PyTorch `F.interpolate(..., mode="bilinear", align_corners=False, antialias=True)` 逐像素对齐的 2-pass RGB 缩放（输出 [0,1] HWC f32）
pub fn resize_rgb_bilinear_aa_f32(img: &RgbImage, out_w: u32, out_h: u32) -> Vec<f32> {
    let (in_w, in_h) = img.dimensions();
    let raw = img.as_raw();
    if in_w == out_w && in_h == out_h {
        return raw.iter().map(|&v| v as f32 / 255.0).collect();
    }
    let x_taps = build_aa_taps(in_w, out_w);
    let y_taps = build_aa_taps(in_h, out_h);

    let (iw, ow, oh) = (in_w as usize, out_w as usize, out_h as usize);
    let mut horiz = vec![0.0_f32; in_h as usize * ow * 3];
    for y in 0..in_h as usize {
        let src_row = &raw[y * iw * 3..(y + 1) * iw * 3];
        let dst_row = &mut horiz[y * ow * 3..(y + 1) * ow * 3];
        for (x, (x0, ws)) in x_taps.iter().enumerate() {
            let (mut r, mut g, mut b) = (0.0_f32, 0.0_f32, 0.0_f32);
            for (k, &w) in ws.iter().enumerate() {
                let p = (x0 + k) * 3;
                r += src_row[p] as f32 * w;
                g += src_row[p + 1] as f32 * w;
                b += src_row[p + 2] as f32 * w;
            }
            let d = x * 3;
            dst_row[d] = r / 255.0;
            dst_row[d + 1] = g / 255.0;
            dst_row[d + 2] = b / 255.0;
        }
    }

    let mut out = vec![0.0_f32; oh * ow * 3];
    for (y, (y0, ws)) in y_taps.iter().enumerate() {
        let dst_row = &mut out[y * ow * 3..(y + 1) * ow * 3];
        for (k, &w) in ws.iter().enumerate() {
            let src_row = &horiz[(y0 + k) * ow * 3..(y0 + k + 1) * ow * 3];
            for (d, &s) in dst_row.iter_mut().zip(src_row.iter()) {
                *d += s * w;
            }
        }
    }
    out
}

/// 抗锯齿双线性 RGB 缩放并量化为 uint8 图像（对齐 PIL.Image.Resampling.BILINEAR）
pub fn resize_rgb_bilinear_aa_u8(img: &RgbImage, out_w: u32, out_h: u32) -> RgbImage {
    let f32_buf = resize_rgb_bilinear_aa_f32(img, out_w, out_h);
    let raw: Vec<u8> = f32_buf
        .into_iter()
        .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect();
    RgbImage::from_raw(out_w, out_h, raw).unwrap_or_else(|| RgbImage::new(out_w, out_h))
}
