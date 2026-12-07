use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex, OnceLock};

use candle_core::{Device, DeviceLocation, Tensor};

use crate::error::{AppError, AppResult};

const MAX_CACHE_ENTRIES: usize = 16;

static DFT_BASIS_CACHE: OnceLock<Mutex<HashMap<(DeviceLocation, usize, usize), Arc<DftBasis>>>> =
    OnceLock::new();

/// 释放全部缓存的 DFT 基矩阵（防止已销毁 CUDA Context 的张量跨生命周期被误用或残留显存）
pub(crate) fn clear_dft_basis_cache() {
    if let Some(map) = DFT_BASIS_CACHE.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

struct DftBasis {
    wc_re: Tensor, // [W, half_w]
    wc_im: Tensor, // [W, half_w]
    hc_re: Tensor, // [H, H]
    hc_im: Tensor, // [H, H]
    hi_re: Tensor, // [H, H]
    hi_im: Tensor, // [H, H]
    wi_re: Tensor, // [half_w, W]
    wi_im: Tensor, // [half_w, W]
}

fn cerr(e: candle_core::Error) -> AppError {
    let msg = e.to_string();
    if msg.contains("CUDA") || msg.contains("DriverError") {
        crate::logging::log_error("inpaint_fft_gpu", "dft", &msg, serde_json::json!({}));
    }
    AppError::Validation(format!("Candle GPU DFT 异常: {msg}"))
}

fn build_basis(h: usize, w: usize, dev: &Device) -> AppResult<Arc<DftBasis>> {
    let half_w = w / 2 + 1;
    let sw = 1.0_f64 / (w as f64).sqrt();
    let sh = 1.0_f64 / (h as f64).sqrt();

    let mut wc_re = vec![0.0_f32; w * half_w];
    let mut wc_im = vec![0.0_f32; w * half_w];
    for u in 0..w {
        for v in 0..half_w {
            let ang = 2.0 * PI * (u as f64) * (v as f64) / (w as f64);
            wc_re[u * half_w + v] = (sw * ang.cos()) as f32;
            wc_im[u * half_w + v] = (-sw * ang.sin()) as f32;
        }
    }

    let mut wi_re = vec![0.0_f32; half_w * w];
    let mut wi_im = vec![0.0_f32; half_w * w];
    for v in 0..half_w {
        let mult = if v == 0 || (w % 2 == 0 && v == w / 2) { 1.0 } else { 2.0 };
        for x in 0..w {
            let ang = 2.0 * PI * (x as f64) * (v as f64) / (w as f64);
            wi_re[v * w + x] = (mult * sw * ang.cos()) as f32;
            wi_im[v * w + x] = (-mult * sw * ang.sin()) as f32;
        }
    }

    let mut hc_re = vec![0.0_f32; h * h];
    let mut hc_im = vec![0.0_f32; h * h];
    let mut hi_re = vec![0.0_f32; h * h];
    let mut hi_im = vec![0.0_f32; h * h];
    for ky in 0..h {
        for y in 0..h {
            let ang = 2.0 * PI * (ky as f64) * (y as f64) / (h as f64);
            let cr = (sh * ang.cos()) as f32;
            let ci = (-sh * ang.sin()) as f32;
            hc_re[ky * h + y] = cr;
            hc_im[ky * h + y] = ci;
            hi_re[y * h + ky] = cr;
            hi_im[y * h + ky] = -ci;
        }
    }

    Ok(Arc::new(DftBasis {
        wc_re: Tensor::from_vec(wc_re, (w, half_w), dev).map_err(cerr)?,
        wc_im: Tensor::from_vec(wc_im, (w, half_w), dev).map_err(cerr)?,
        hc_re: Tensor::from_vec(hc_re, (h, h), dev).map_err(cerr)?,
        hc_im: Tensor::from_vec(hc_im, (h, h), dev).map_err(cerr)?,
        hi_re: Tensor::from_vec(hi_re, (h, h), dev).map_err(cerr)?,
        hi_im: Tensor::from_vec(hi_im, (h, h), dev).map_err(cerr)?,
        wi_re: Tensor::from_vec(wi_re, (half_w, w), dev).map_err(cerr)?,
        wi_im: Tensor::from_vec(wi_im, (half_w, w), dev).map_err(cerr)?,
    }))
}

fn get_basis(h: usize, w: usize, dev: &Device) -> AppResult<Arc<DftBasis>> {
    let map = DFT_BASIS_CACHE.get_or_init(Default::default);
    let loc = dev.location();
    let key = (loc, h, w);
    {
        let g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = g.get(&key) {
            if found.wc_re.device().same_device(dev) {
                return Ok(Arc::clone(found));
            }
        }
    }
    let built = build_basis(h, w, dev)?;
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    // 淘汰同一 DeviceLocation 上绑定于旧 CUDA Context 的过期条目
    g.retain(|k, v| k.0 != loc || v.wc_re.device().same_device(dev));
    if g.len() >= MAX_CACHE_ENTRIES {
        g.clear();
    }
    g.insert(key, Arc::clone(&built));
    Ok(built)
}

/// GPU/Tensor 2D 正交实信号 RFFT（对齐 `torch.fft.rfft2(x, norm="ortho")`），输出 `(B, C*2, H, W/2+1)` 实虚通道交错
pub(crate) fn rfft2_ortho_tensor(x: &Tensor) -> AppResult<Tensor> {
    let (b, c, h, w) = x.dims4().map_err(cerr)?;
    let half_w = w / 2 + 1;
    let basis = get_basis(h, w, x.device())?;
    let x_2d = x.reshape((b * c * h, w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let r_re = x_2d.matmul(&basis.wc_re).map_err(cerr)?;
    let r_im = x_2d.matmul(&basis.wc_im).map_err(cerr)?;

    let col_re = r_re.reshape((b * c, h, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((h, b * c * half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let col_im = r_im.reshape((b * c, h, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((h, b * c * half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let out_re = (basis.hc_re.matmul(&col_re).map_err(cerr)? - basis.hc_im.matmul(&col_im).map_err(cerr)?).map_err(cerr)?;
    let out_im = (basis.hc_re.matmul(&col_im).map_err(cerr)? + basis.hc_im.matmul(&col_re).map_err(cerr)?).map_err(cerr)?;

    let re_bc = out_re.reshape((h, b * c, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((b, c, 1, h, half_w)).map_err(cerr)?;
    let im_bc = out_im.reshape((h, b * c, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((b, c, 1, h, half_w)).map_err(cerr)?;
    Tensor::cat(&[&re_bc, &im_bc], 2).map_err(cerr)?.reshape((b, c * 2, h, half_w)).map_err(cerr)
}

/// GPU/Tensor 2D 正交实信号 IRFFT（对齐 `torch.fft.irfft2(..., s=(h, w), norm="ortho")`），输出 `(B, out_c, H, W)`
pub(crate) fn irfft2_ortho_tensor(y: &Tensor, h: usize, w: usize) -> AppResult<Tensor> {
    let (b, c2, yh, half_w) = y.dims4().map_err(cerr)?;
    let out_c = c2 / 2;
    if yh != h || half_w != w / 2 + 1 || c2 % 2 != 0 {
        return Err(AppError::Validation(format!("IRFFT 频谱维度异常: ({b}, {c2}, {yh}, {half_w}) vs ({h}, {w})")));
    }
    let basis = get_basis(h, w, y.device())?;
    let pair = y.reshape((b * out_c, 2, h, half_w)).map_err(cerr)?;
    let f_re = pair.narrow(1, 0, 1).map_err(cerr)?.squeeze(1).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((h, b * out_c * half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let f_im = pair.narrow(1, 1, 1).map_err(cerr)?.squeeze(1).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((h, b * out_c * half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;

    let mix_re = (basis.hi_re.matmul(&f_re).map_err(cerr)? - basis.hi_im.matmul(&f_im).map_err(cerr)?).map_err(cerr)?;
    let mix_im = (basis.hi_re.matmul(&f_im).map_err(cerr)? + basis.hi_im.matmul(&f_re).map_err(cerr)?).map_err(cerr)?;

    let m_re = mix_re.reshape((h, b * out_c, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((b * out_c * h, half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let m_im = mix_im.reshape((h, b * out_c, half_w)).map_err(cerr)?.permute((1, 0, 2)).map_err(cerr)?.reshape((b * out_c * h, half_w)).map_err(cerr)?.contiguous().map_err(cerr)?;
    let out = (m_re.matmul(&basis.wi_re).map_err(cerr)? + m_im.matmul(&basis.wi_im).map_err(cerr)?).map_err(cerr)?;
    out.reshape((b, out_c, h, w)).map_err(cerr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::inpaint_fft::{irfft2_ortho_plane, rfft2_ortho_plane};

    #[test]
    fn test_gpu_dft_matches_rustfft_even_and_odd() {
        for (h, w) in [(7, 8), (8, 9), (16, 16), (15, 13)] {
            let plane: Vec<f32> = (0..h * w).map(|i| ((i as f32 * 0.19).sin() + (i as f32 * 0.05).cos()) * 0.7).collect();
            let t = Tensor::from_vec(plane.clone(), (1, 1, h, w), &Device::Cpu).unwrap();
            let spec_t = rfft2_ortho_tensor(&t).unwrap();
            let spec_vec = spec_t.flatten_all().unwrap().to_vec1::<f32>().unwrap();
            let half_w = w / 2 + 1;
            let ref_spec = rfft2_ortho_plane(&plane, h, w);
            for idx in 0..h * half_w {
                assert!((spec_vec[idx] - ref_spec[idx].re).abs() < 1e-4, "({h},{w}) re[{idx}]");
                assert!((spec_vec[h * half_w + idx] - ref_spec[idx].im).abs() < 1e-4, "({h},{w}) im[{idx}]");
            }
            let recon_t = irfft2_ortho_tensor(&spec_t, h, w).unwrap().flatten_all().unwrap().to_vec1::<f32>().unwrap();
            let ref_recon = irfft2_ortho_plane(&ref_spec, h, w);
            for idx in 0..h * w {
                assert!((recon_t[idx] - ref_recon[idx]).abs() < 1e-4, "({h},{w}) irfft[{idx}]");
                assert!((recon_t[idx] - plane[idx]).abs() < 1e-4, "({h},{w}) roundtrip[{idx}]");
            }
        }
    }
}
