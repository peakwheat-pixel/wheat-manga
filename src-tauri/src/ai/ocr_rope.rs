use image::{imageops::FilterType, RgbImage};
use ndarray::{Array2, Array4};

/// Hayai v2.5 NaFlex 预处理与 2D mRoPE 旋转位置表构造
pub struct HayaiVisionInput {
    pub grid_rows: usize,
    pub grid_cols: usize,
    pub patches: Array2<f32>, // [N, 768]
}

/// 按长宽比缩放至 16 的倍数且总 patch 数 <= 384（保持自然边长奇偶性，不拉伸变形）
pub fn prepare_naflex_patches(rgb: &RgbImage) -> HayaiVisionInput {
    let w = rgb.width().max(16) as f32;
    let h = rgb.height().max(16) as f32;
    let max_patches = 384.0_f32;
    let cur_patches = (w / 16.0) * (h / 16.0);
    let scale = if cur_patches > max_patches {
        (max_patches / cur_patches).sqrt()
    } else {
        1.0
    };

    let mut rows = ((h * scale) / 16.0).round().max(1.0) as usize;
    let mut cols = ((w * scale) / 16.0).round().max(1.0) as usize;
    while rows * cols > 384 && (rows > 1 || cols > 1) {
        if rows >= cols && rows > 1 {
            rows -= 1;
        } else if cols > 1 {
            cols -= 1;
        }
    }

    let resized = image::imageops::resize(
        rgb,
        (cols * 16) as u32,
        (rows * 16) as u32,
        FilterType::CatmullRom,
    );

    let n = rows * cols;
    let mut patches = Array2::<f32>::zeros((n, 768));
    for pr in 0..rows {
        for pc in 0..cols {
            let patch_idx = pr * cols + pc;
            let mut k = 0;
            for py in 0..16 {
                for px in 0..16 {
                    let p = resized.get_pixel((pc * 16 + px) as u32, (pr * 16 + py) as u32).0;
                    for c in 0..3 {
                        patches[[patch_idx, k]] = (p[c] as f32 / 255.0 - 0.5) / 0.5;
                        k += 1;
                    }
                }
            }
        }
    }

    HayaiVisionInput {
        grid_rows: rows,
        grid_cols: cols,
        patches,
    }
}

/// 在 768 维视觉特征网格层面执行边缘复制填充（replicate-pad）至偶数边长
pub fn replicate_pad_features(feats: &[f32], rows: usize, cols: usize) -> (Vec<f32>, usize, usize) {
    let pad_r = if rows % 2 != 0 { rows + 1 } else { rows };
    let pad_c = if cols % 2 != 0 { cols + 1 } else { cols };
    if pad_r == rows && pad_c == cols {
        return (feats.to_vec(), pad_r, pad_c);
    }
    let dim = 768;
    let mut out = vec![0.0_f32; pad_r * pad_c * dim];
    for r in 0..pad_r {
        let sr = r.min(rows - 1);
        for c in 0..pad_c {
            let sc = c.min(cols - 1);
            let src = (sr * cols + sc) * dim;
            let dst = (r * pad_c + c) * dim;
            out[dst..dst + dim].copy_from_slice(&feats[src..src + dim]);
        }
    }
    (out, pad_r, pad_c)
}

/// 2x2 pixel-unshuffle: [rows * cols, 768] -> [1, (rows/2)*(cols/2), 3072]
pub fn pixel_unshuffle_2x2(feats: &[f32], rows: usize, cols: usize) -> Vec<f32> {
    let out_r = rows / 2;
    let out_c = cols / 2;
    let mut out = vec![0.0_f32; out_r * out_c * 3072];
    for r in 0..out_r {
        for c in 0..out_c {
            let dst_token = r * out_c + c;
            let dst_base = dst_token * 3072;
            for dy in 0..2 {
                for dx in 0..2 {
                    let src_token = (r * 2 + dy) * cols + (c * 2 + dx);
                    let src_base = src_token * 768;
                    let sub_offset = dy * 2 + dx;
                    for ch in 0..768 {
                        out[dst_base + ch * 4 + sub_offset] = feats[src_base + ch];
                    }
                }
            }
        }
    }
    out
}

/// 生成 2D mRoPE 表的 cos / sin（维度 32）：视觉 token 用 (y*f, x*f)，文本用 (t*f, t*f)
pub fn build_mrope_pair(pos_y: f32, pos_x: f32) -> ([f32; 32], [f32; 32]) {
    let mut cos_row = [0.0_f32; 32];
    let mut sin_row = [0.0_f32; 32];
    for k in 0..16 {
        let freq = 1.0_f32 / 10000.0_f32.powf((2 * k) as f32 / 32.0);
        let ay = pos_y * freq;
        let ax = pos_x * freq;
        cos_row[k] = ay.cos();
        sin_row[k] = ay.sin();
        cos_row[16 + k] = ax.cos();
        sin_row[16 + k] = ax.sin();
    }
    (cos_row, sin_row)
}

/// 构造 prefill 阶段的 additive attention mask: [1, 1, M+1, M+1]（视觉不可见 BOS）
pub fn build_prefill_mask(m_vis: usize) -> Array4<f32> {
    let total = m_vis + 1;
    let mut mask = Array4::<f32>::zeros((1, 1, total, total));
    for r in 0..m_vis {
        mask[[0, 0, r, m_vis]] = f32::NEG_INFINITY;
    }
    mask
}
