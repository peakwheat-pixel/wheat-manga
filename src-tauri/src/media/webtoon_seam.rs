use serde::{Deserialize, Serialize};

fn default_merge_first() -> bool {
    true
}

fn default_target_height() -> u32 {
    5000
}

fn default_min_height() -> u32 {
    2400
}

fn default_max_height() -> u32 {
    10000
}

fn default_hard_max_height() -> u32 {
    20000
}

fn default_output_format() -> String {
    "auto".to_string()
}

/// 条漫留白智能切图选项
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebtoonSplitOptions {
    #[serde(default = "default_merge_first")]
    pub merge_first: bool,
    #[serde(default = "default_target_height")]
    pub target_height: u32,
    #[serde(default = "default_min_height")]
    pub min_height: u32,
    #[serde(default = "default_max_height")]
    pub max_height: u32,
    #[serde(default = "default_hard_max_height")]
    pub hard_max_height: u32,
    #[serde(default = "default_output_format")]
    pub output_format: String,
}

impl Default for WebtoonSplitOptions {
    fn default() -> Self {
        Self {
            merge_first: default_merge_first(),
            target_height: default_target_height(),
            min_height: default_min_height(),
            max_height: default_max_height(),
            hard_max_height: default_hard_max_height(),
            output_format: default_output_format(),
        }
    }
}

impl WebtoonSplitOptions {
    /// 钳制边界并规范化输出格式，避免异常高度阈值导致死循环或切得过碎
    pub fn normalized(&self) -> Self {
        let target_height = self.target_height.clamp(1200, 16000);
        let min_height = self
            .min_height
            .clamp(600, target_height.saturating_sub(200).max(600));
        let max_height = self
            .max_height
            .clamp(target_height.max(min_height + 200), 20000);
        let hard_max_height = self.hard_max_height.clamp(max_height, 24000);
        let output_format = if self.output_format.eq_ignore_ascii_case("png") {
            "png".to_string()
        } else {
            "auto".to_string()
        };
        Self {
            merge_first: self.merge_first,
            target_height,
            min_height,
            max_height,
            hard_max_height,
            output_format,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutTier {
    SolidBand,
    LowGradient,
    MinEnergy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeamCut {
    pub y: u32,
    pub tier: CutTier,
}

struct RowMetrics {
    row_std: f32,
    vert_diff: f32,
    horiz_grad: f32,
}

fn compute_row_metrics(rgb: &[u8], width: usize, y: usize, step_x: usize) -> RowMetrics {
    let row_bytes = width * 3;
    let cur = &rgb[y * row_bytes..(y + 1) * row_bytes];
    let prev = &rgb[(y - 1) * row_bytes..y * row_bytes];

    let mut sum = [0.0_f64; 3];
    let mut sum_sq = [0.0_f64; 3];
    let mut vdiff = 0.0_f64;
    let mut hgrad = 0.0_f64;
    let mut count = 0_usize;
    let mut prev_px: Option<[f64; 3]> = None;

    for x in (0..width).step_by(step_x) {
        let p = x * 3;
        let px = [cur[p] as f64, cur[p + 1] as f64, cur[p + 2] as f64];
        for c in 0..3 {
            sum[c] += px[c];
            sum_sq[c] += px[c] * px[c];
            vdiff += (px[c] - prev[p + c] as f64).abs();
        }
        if let Some(p_last) = prev_px {
            hgrad += (px[0] - p_last[0]).abs() + (px[1] - p_last[1]).abs() + (px[2] - p_last[2]).abs();
        }
        prev_px = Some(px);
        count += 1;
    }

    let n = count.max(1) as f64;
    let mut max_std = 0.0_f64;
    for c in 0..3 {
        let mean = sum[c] / n;
        let var = (sum_sq[c] / n - mean * mean).max(0.0);
        max_std = max_std.max(var.sqrt());
    }
    let h_pairs = count.saturating_sub(1).max(1) as f64;
    RowMetrics {
        row_std: max_std as f32,
        vert_diff: (vdiff / (3.0 * n)) as f32,
        horiz_grad: (hgrad / (3.0 * h_pairs)) as f32,
    }
}

fn find_solid_band(
    metrics: &[RowMetrics],
    lo: u32,
    hi: u32,
    target_height: u32,
    min_band_len: u32,
) -> Option<u32> {
    let mut best: Option<(u32, u32, u32)> = None; // (dist_to_target, band_len, mid_y)
    let mut run_start: Option<u32> = None;
    let limit = (hi - lo) as usize;

    for idx in 0..=limit {
        let y = lo + idx as u32;
        let m = &metrics[idx];
        let is_solid = m.row_std <= 3.5 && m.vert_diff <= 3.5;
        match (run_start, is_solid) {
            (None, true) => run_start = Some(y),
            (Some(s), false) => {
                let len = y - s;
                if len >= min_band_len {
                    let mid = (s + y - 1) / 2;
                    let dist = mid.abs_diff(target_height);
                    if best.is_none_or(|(bd, bl, _)| dist < bd || (dist == bd && len > bl)) {
                        best = Some((dist, len, mid));
                    }
                }
                run_start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = run_start {
        let len = hi - s + 1;
        if len >= min_band_len {
            let mid = (s + hi) / 2;
            let dist = mid.abs_diff(target_height);
            if best.is_none_or(|(bd, bl, _)| dist < bd || (dist == bd && len > bl)) {
                best = Some((dist, len, mid));
            }
        }
    }
    best.map(|(_, _, mid)| mid)
}

fn smooth_avg<F>(metrics: &[RowMetrics], idx: usize, radius: usize, f: F) -> f32
where
    F: Fn(&RowMetrics) -> f32,
{
    let lo = idx.saturating_sub(radius);
    let hi = (idx + radius).min(metrics.len() - 1);
    let mut sum = 0.0_f32;
    for m in &metrics[lo..=hi] {
        sum += f(m);
    }
    sum / (hi - lo + 1) as f32
}

/// 在 [min_height, max_height/hard_max_height] 窗口内按三级优先级寻找最佳留白/低频刀口
pub fn find_preferred_seam(
    rgb: &[u8],
    width: u32,
    height: u32,
    opts: &WebtoonSplitOptions,
    force_fallback: bool,
) -> Option<SeamCut> {
    if width == 0 || height <= opts.min_height {
        return None;
    }
    let needed = (width as usize).checked_mul(height as usize)?.checked_mul(3)?;
    if rgb.len() < needed {
        return None;
    }

    let lo = opts.min_height.min(height - 1).max(1);
    let soft_hi = opts.max_height.min(height - 1);
    let hard_hi = if force_fallback {
        opts.hard_max_height.min(height - 1)
    } else {
        soft_hi
    };
    if hard_hi <= lo {
        return None;
    }

    let step_x = (width as usize / 256).max(1);
    let len = (hard_hi - lo + 1) as usize;
    let mut metrics = Vec::with_capacity(len);
    for y in lo..=hard_hi {
        metrics.push(compute_row_metrics(rgb, width as usize, y as usize, step_x));
    }

    let soft_len = (soft_hi.saturating_sub(lo) + 1) as usize;
    if soft_hi >= lo {
        let slice = &metrics[..soft_len.min(metrics.len())];
        if let Some(y) = find_solid_band(slice, lo, soft_hi, opts.target_height, 16)
            .or_else(|| find_solid_band(slice, lo, soft_hi, opts.target_height, 8))
        {
            return Some(SeamCut { y, tier: CutTier::SolidBand });
        }
    }
    if !force_fallback {
        return None;
    }
    if hard_hi > soft_hi {
        if let Some(y) = find_solid_band(&metrics, lo, hard_hi, opts.target_height, 16)
            .or_else(|| find_solid_band(&metrics, lo, hard_hi, opts.target_height, 8))
        {
            return Some(SeamCut { y, tier: CutTier::SolidBand });
        }
    }

    // 二级刀口：仅在 [min_height, max_height] 内寻找 9 行滑动窗口低水平梯度带（避开高频文字与气泡线框）
    let soft_slice = &metrics[..soft_len.min(metrics.len())];
    let target_f = opts.target_height.max(1) as f32;
    let mut best_low: Option<(f32, u32)> = None;
    for idx in 0..soft_slice.len() {
        let y = lo + idx as u32;
        let smooth_h = smooth_avg(soft_slice, idx, 4, |m| m.horiz_grad);
        if smooth_h <= 14.0 {
            let cost = smooth_h * 4.0
                + soft_slice[idx].vert_diff * 2.0
                + (y.abs_diff(opts.target_height) as f32 / target_f) * 12.0;
            if best_low.is_none_or(|(bc, _)| cost < bc) {
                best_low = Some((cost, y));
            }
        }
    }
    if let Some((_, y)) = best_low {
        return Some(SeamCut { y, tier: CutTier::LowGradient });
    }

    // 三级兜底：在 [min_height, max_height] 内取 5 行窗口总边缘能量最小行
    let mut best_min: Option<(f32, u32, u32)> = None;
    for idx in 0..soft_slice.len() {
        let y = lo + idx as u32;
        let energy = smooth_avg(soft_slice, idx, 2, |m| m.horiz_grad + m.vert_diff);
        let dist = y.abs_diff(opts.target_height);
        if best_min.is_none_or(|(be, bd, _)| energy < be - 1e-4 || ((energy - be).abs() <= 1e-4 && dist < bd)) {
            best_min = Some((energy, dist, y));
        }
    }
    best_min.map(|(_, _, y)| SeamCut { y, tier: CutTier::MinEnergy })
}
