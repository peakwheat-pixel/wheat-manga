use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::error::{AppError, AppResult};

#[cfg(all(feature = "cuda", not(feature = "cudnn")))]
compile_error!("启用 cuda 时必须同时启用 cudnn，避免 1536 分块走 im2col 导致巨额显存分配");
#[cfg(all(feature = "cudnn", not(feature = "cuda")))]
compile_error!("cudnn 特性不能脱离 cuda 单独启用");

pub const IM2COL_FALLBACK_TILE: u32 = 384;

// 启用 cuDNN 后不再分配 im2col 巨型临时缓冲，常规漫画页（<= 3MP）可直接整图保留全局 FFT 上下文；
// 未启用 cudnn 时按 IM2COL_FALLBACK_TILE(384) 分块，im2col 末层 7x7 缓冲仅约 1.71 GiB（<= 2 GiB）
#[cfg(feature = "cudnn")]
pub const TILE_SIZE: u32 = 1536;
#[cfg(feature = "cudnn")]
pub const OVERLAP: u32 = 256;
#[cfg(feature = "cudnn")]
pub const SAFE_MAX_PIXELS: u64 = 3_000_000;

#[cfg(not(feature = "cudnn"))]
pub const TILE_SIZE: u32 = IM2COL_FALLBACK_TILE;
#[cfg(not(feature = "cudnn"))]
pub const OVERLAP: u32 = 96;
#[cfg(not(feature = "cudnn"))]
pub const SAFE_MAX_PIXELS: u64 = 150_000;

const STEP: u32 = TILE_SIZE - OVERLAP;

/// 计算末层 7x7 (c_in=64) im2col 临时缓冲字节数，用于显存预算静态校验
pub fn im2col_buffer_bytes(tile: u32) -> u64 {
    (tile as u64) * (tile as u64) * 64 * 49 * 4
}

pub(crate) fn axis_windows(total: u32) -> Vec<(u32, u32)> {
    if total <= TILE_SIZE {
        return vec![(0, total)];
    }
    let mut wins = Vec::new();
    let mut pos = 0_u32;
    while pos < total {
        let mut s = pos;
        let e = (pos + TILE_SIZE).min(total);
        if e - s < TILE_SIZE {
            s = total - TILE_SIZE;
        }
        wins.push((s, e));
        if e >= total {
            break;
        }
        pos += STEP;
    }
    wins
}

/// 计算 1D 重叠区间线性羽化权重（贴近整图首尾端不衰减；内侧重叠带平滑 0->1 过渡）
pub(crate) fn axis_feather_weight(pos: u32, start: u32, end: u32, total: u32) -> f32 {
    let mut w = 1.0_f32;
    if start > 0 {
        w = w.min(((pos - start + 1) as f32 / OVERLAP as f32).clamp(0.0, 1.0));
    }
    if end < total {
        w = w.min(((end - pos) as f32 / OVERLAP as f32).clamp(0.0, 1.0));
    }
    w.max(1e-4)
}

/// 对大图/长图执行 2D 重叠羽化切片 LaMa 推理（跳过空掩膜块），兼顾防 CUDA im2col 溢出与无缝过渡
pub(crate) fn run_tiled_inpaint<F>(
    rgb: &ImageBuffer,
    mask: &MaskBuffer,
    infer_single: F,
) -> AppResult<ImageBuffer>
where
    F: Fn(&ImageBuffer, &MaskBuffer) -> AppResult<ImageBuffer>,
{
    let (w, h) = (rgb.width, rgb.height);
    let pixels = (w as usize) * (h as usize);
    if rgb.rgb.len() != pixels * 3 || mask.data.len() != pixels {
        return Err(AppError::Validation(format!(
            "分块擦除的图像与掩膜尺寸不一致: 图像 {w}×{h}，图像缓冲 {} 字节，掩膜缓冲 {} 字节",
            rgb.rgb.len(),
            mask.data.len()
        )));
    }
    let pw = ((w + 7) & !7) as u64;
    let ph = ((h + 7) & !7) as u64;
    if pw * ph <= SAFE_MAX_PIXELS {
        return infer_single(rgb, mask);
    }

    let x_wins = axis_windows(w);
    let y_wins = axis_windows(h);
    let wu = w as usize;
    let total_px = wu * h as usize;
    let mut rgb_acc = vec![0.0_f32; total_px * 3];
    let mut weight_acc = vec![0.0_f32; total_px];

    for &(y0, y1) in &y_wins {
        for &(x0, x1) in &x_wins {
            let tw = (x1 - x0) as usize;
            let th = (y1 - y0) as usize;
            let mut tile_mask = Vec::with_capacity(tw * th);
            let mut has_mask = false;
            for py in y0..y1 {
                let row_off = py as usize * wu;
                let sl = &mask.data[row_off + x0 as usize..row_off + x1 as usize];
                if !has_mask && sl.iter().any(|&v| v > 127) {
                    has_mask = true;
                }
                tile_mask.extend_from_slice(sl);
            }
            if !has_mask {
                continue;
            }

            let mut tile_rgb = Vec::with_capacity(tw * th * 3);
            for py in y0..y1 {
                let off = (py as usize * wu + x0 as usize) * 3;
                tile_rgb.extend_from_slice(&rgb.rgb[off..off + tw * 3]);
            }
            let out = infer_single(
                &ImageBuffer { width: x1 - x0, height: y1 - y0, rgb: tile_rgb },
                &MaskBuffer { width: x1 - x0, height: y1 - y0, data: tile_mask },
            )?;

            for py in y0..y1 {
                let wy = axis_feather_weight(py, y0, y1, h);
                let ly = (py - y0) as usize;
                for px in x0..x1 {
                    let gi = py as usize * wu + px as usize;
                    if mask.data[gi] <= 127 {
                        continue;
                    }
                    let wxy = wy * axis_feather_weight(px, x0, x1, w);
                    let src = (ly * tw + (px - x0) as usize) * 3;
                    let dst = gi * 3;
                    rgb_acc[dst] += out.rgb[src] as f32 * wxy;
                    rgb_acc[dst + 1] += out.rgb[src + 1] as f32 * wxy;
                    rgb_acc[dst + 2] += out.rgb[src + 2] as f32 * wxy;
                    weight_acc[gi] += wxy;
                }
            }
        }
    }

    let mut final_rgb = rgb.rgb.clone();
    for (gi, &wsum) in weight_acc.iter().enumerate() {
        if wsum > 0.0 && mask.data[gi] > 127 {
            let p = gi * 3;
            for c in 0..3 {
                final_rgb[p + c] = (rgb_acc[p + c] / wsum).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(ImageBuffer { width: w, height: h, rgb: final_rgb })
}
