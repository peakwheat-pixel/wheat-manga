use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::error::AppResult;

// candle-core 0.11.1 的 CUDA im2col 以 u32 传递 dst_el；对 final_conv (64*7*7=3136) 需保证单块像素 <= 1.05M
const TILE_SIZE: u32 = 960;
const OVERLAP: u32 = 192;
const STEP: u32 = TILE_SIZE - OVERLAP;
const SAFE_MAX_PIXELS: u64 = 1_050_000;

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

/// 对大图/长图执行 2D 重叠切片 LaMa 推理（跳过全零掩膜块），规避 CUDA im2col u32 溢出与长条漫 OOM
pub(crate) fn run_tiled_inpaint<F>(
    rgb: &ImageBuffer,
    mask: &MaskBuffer,
    infer_single: F,
) -> AppResult<ImageBuffer>
where
    F: Fn(&ImageBuffer, &MaskBuffer) -> AppResult<ImageBuffer>,
{
    let (w, h) = (rgb.width, rgb.height);
    let pw = ((w + 7) & !7) as u64;
    let ph = ((h + 7) & !7) as u64;
    if pw * ph <= SAFE_MAX_PIXELS {
        return infer_single(rgb, mask);
    }

    let x_wins = axis_windows(w);
    let y_wins = axis_windows(h);
    let mut final_rgb = rgb.rgb.clone();
    let wu = w as usize;

    for (yi, &(y0, y1)) in y_wins.iter().enumerate() {
        let wy0 = if yi == 0 { 0 } else { (y0 + y_wins[yi - 1].1) / 2 };
        let wy1 = if yi + 1 == y_wins.len() { h } else { (y_wins[yi + 1].0 + y1) / 2 };

        for (xi, &(x0, x1)) in x_wins.iter().enumerate() {
            let wx0 = if xi == 0 { 0 } else { (x0 + x_wins[xi - 1].1) / 2 };
            let wx1 = if xi + 1 == x_wins.len() { w } else { (x_wins[xi + 1].0 + x1) / 2 };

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

            for py in wy0..wy1 {
                let ly = (py - y0) as usize;
                for px in wx0..wx1 {
                    if mask.data[py as usize * wu + px as usize] > 127 {
                        let lx = (px - x0) as usize;
                        let src = (ly * tw + lx) * 3;
                        let dst = (py as usize * wu + px as usize) * 3;
                        final_rgb[dst..dst + 3].copy_from_slice(&out.rgb[src..src + 3]);
                    }
                }
            }
        }
    }

    Ok(ImageBuffer { width: w, height: h, rgb: final_rgb })
}
