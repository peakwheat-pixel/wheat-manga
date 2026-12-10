use std::path::PathBuf;
use std::sync::Mutex;

use ndarray::Array4;
use ort::session::Session;
use ort::value::TensorRef;

use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::error::{AppError, AppResult};

const UPSCALE_CUDA_MEM_LIMIT: usize = 3 * 1024 * 1024 * 1024;
const TILE_SIZE: u32 = 512;
const OVERLAP: u32 = 32;

/// ONNX 超分引擎（支持 512px 分块、32px 重叠线性羽化拼接与可选倍数补边）
pub struct OrtUpscaler {
    session: Mutex<Session>,
    default_scale: u8,
    pad_multiple: u32,
}

impl OrtUpscaler {
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let weight_rel = info
            .files
            .iter()
            .find(|f| f.role == "weights")
            .or_else(|| info.files.first())
            .map(|f| f.path.as_str())
            .ok_or_else(|| AppError::NotFound(format!("超分插件 `{}` 未声明权重文件", info.id)))?;
        let path = PathBuf::from(&info.dir_path).join(weight_rel);
        let default_scale = info
            .defaults
            .as_ref()
            .and_then(|d| d.get("scale"))
            .and_then(|v| v.as_u64())
            .map(|v| v.clamp(2, 4) as u8)
            .unwrap_or(2);
        let pad_multiple = info
            .input
            .as_ref()
            .and_then(|d| d.get("pad_multiple"))
            .and_then(|v| v.as_u64())
            .map(|v| v.clamp(1, 64) as u32)
            .unwrap_or(1);
        let session = build_ort_session(&path, UPSCALE_CUDA_MEM_LIMIT)?;
        Ok(Self { session: Mutex::new(session), default_scale, pad_multiple })
    }

    fn run_tile(&self, tile: &ImageBuffer) -> AppResult<(u32, u32, Vec<f32>)> {
        let (tw, th) = (tile.width as usize, tile.height as usize);
        let pm = self.pad_multiple as usize;
        let pw = if pm > 1 { tw.div_ceil(pm) * pm } else { tw };
        let ph = if pm > 1 { th.div_ceil(pm) * pm } else { th };

        let mut input = Array4::<f32>::zeros((1, 3, ph, pw));
        for y in 0..ph {
            let sy = y.min(th.saturating_sub(1));
            for x in 0..pw {
                let sx = x.min(tw.saturating_sub(1));
                let idx = (sy * tw + sx) * 3;
                input[[0, 0, y, x]] = tile.rgb[idx] as f32 / 255.0;
                input[[0, 1, y, x]] = tile.rgb[idx + 1] as f32 / 255.0;
                input[[0, 2, y, x]] = tile.rgb[idx + 2] as f32 / 255.0;
            }
        }
        let mut guard = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let tensor_ref = TensorRef::from_array_view(input.view())
            .map_err(|e| AppError::Validation(format!("构造超分输入张量失败: {e}")))?;
        let outputs = guard
            .run(ort::inputs![tensor_ref])
            .map_err(|e| AppError::Validation(format!("ONNX 超分推理失败: {e}")))?;
        let (_name, out_val) = outputs
            .iter()
            .next()
            .ok_or_else(|| AppError::Validation("超分模型未返回输出张量".to_string()))?;
        let (shape, data) = out_val
            .try_extract_tensor::<f32>()
            .map_err(|e| AppError::Validation(format!("提取超分输出失败: {e}")))?;
        if shape.len() != 4 || shape[1] < 3 {
            return Err(AppError::Validation(format!("非法的超分输出维度: {:?}", &*shape)));
        }
        let (full_oh, full_ow) = (shape[2] as usize, shape[3] as usize);
        if full_ow == 0 || full_oh == 0 {
            return Err(AppError::Validation("超分模型返回零空间维度输出".to_string()));
        }
        let crop_ow = if pw == tw { full_ow } else { ((tw as f64 / pw as f64) * full_ow as f64).round() as usize };
        let crop_oh = if ph == th { full_oh } else { ((th as f64 / ph as f64) * full_oh as f64).round() as usize };
        let (ow, oh) = (crop_ow.clamp(1, full_ow), crop_oh.clamp(1, full_oh));
        let plane = full_oh * full_ow;
        let mut rgb = vec![0.0_f32; ow * oh * 3];
        for y in 0..oh {
            for x in 0..ow {
                let src_i = y * full_ow + x;
                let dst_i = (y * ow + x) * 3;
                rgb[dst_i] = data[src_i].clamp(0.0, 1.0) * 255.0;
                rgb[dst_i + 1] = data[plane + src_i].clamp(0.0, 1.0) * 255.0;
                rgb[dst_i + 2] = data[plane * 2 + src_i].clamp(0.0, 1.0) * 255.0;
            }
        }
        Ok((ow as u32, oh as u32, rgb))
    }
}

pub(crate) fn tile_ranges(total: u32, tile_size: u32, overlap: u32) -> Vec<(u32, u32)> {
    if total <= tile_size {
        return vec![(0, total)];
    }
    let step = tile_size.saturating_sub(overlap).max(1);
    let mut out = Vec::new();
    let mut pos = 0_u32;
    while pos < total {
        let end = (pos + tile_size).min(total);
        let start = if end - pos < tile_size { total.saturating_sub(tile_size) } else { pos };
        out.push((start, end));
        if end == total {
            break;
        }
        pos += step;
    }
    out
}

/// 超分输出像素上限，沿用图片导入通道的 128MP：累加缓冲是 f32 × 3 通道加权重，128MP 时约 2GB
const MAX_OUTPUT_PIXELS: u64 = 128_000_000;

/// 输出画布超过上限时拒绝，避免一次性分配数 GB 的累加缓冲
pub(crate) fn check_output_budget(out_w: u32, out_h: u32) -> AppResult<()> {
    let pixels = out_w as u64 * out_h as u64;
    if pixels > MAX_OUTPUT_PIXELS {
        return Err(AppError::Validation(format!(
            "超分输出 {out_w}×{out_h}（{pixels} 像素）超过上限 {MAX_OUTPUT_PIXELS} 像素，请降低倍率或关闭超分后再导出"
        )));
    }
    Ok(())
}

/// 请求倍率有效时用请求值，否则回落到模型声明的默认倍率，使倍率一致性校验对未指定倍率的调用也生效
pub(crate) fn resolve_upscale_scale(requested: u8, default_scale: u8) -> u8 {
    if requested >= 2 { requested } else { default_scale.clamp(2, 4) }
}

/// 1D 线性羽化权重（修复 u32 下溢，边缘到中央从 1/margin 单调增至 1.0）
pub(crate) fn feather_weight_1d(pos: u32, len: u32, margin: f32) -> f32 {
    if len <= 1 {
        return 1.0;
    }
    let dist = pos.min((len - 1).saturating_sub(pos));
    ((dist as f32 + 1.0) / margin.max(1.0)).min(1.0)
}

fn validate_tile_scale(requested: u8, tw: u32, th: u32, ow: u32, oh: u32) -> AppResult<(f32, f32)> {
    if ow == 0 || oh == 0 {
        return Err(AppError::Validation("超分模型返回空输出尺寸".to_string()));
    }
    let sx = ow as f32 / tw as f32;
    let sy = oh as f32 / th as f32;
    if requested >= 2 {
        let req = requested as f32;
        if (sx - req).abs() / req > 0.02 || (sy - req).abs() / req > 0.02 {
            return Err(AppError::Validation(format!(
                "超分模型实际倍率 ({sx:.2}x, {sy:.2}x) 与请求倍率 ({requested}x) 不一致"
            )));
        }
    }
    Ok((sx, sy))
}

fn extract_tile(rgb: &ImageBuffer, x0: u32, y0: u32, x1: u32, y1: u32) -> ImageBuffer {
    let (tw, th) = (x1 - x0, y1 - y0);
    let mut sub = vec![0_u8; (tw as usize) * (th as usize) * 3];
    for sy in 0..th {
        let src_off = (((y0 + sy) * rgb.width + x0) * 3) as usize;
        let dst_off = (sy * tw * 3) as usize;
        sub[dst_off..dst_off + (tw as usize) * 3].copy_from_slice(&rgb.rgb[src_off..src_off + (tw as usize) * 3]);
    }
    ImageBuffer { width: tw, height: th, rgb: sub }
}

/// 分块超分与重叠羽化拼接（requested_scale < 2 时按首块实测倍率自适应分配画布）
pub(crate) fn upscale_tiled_with<F>(
    rgb: &ImageBuffer,
    requested_scale: u8,
    tile_size: u32,
    overlap: u32,
    mut run_tile: F,
) -> AppResult<ImageBuffer>
where
    F: FnMut(&ImageBuffer) -> AppResult<(u32, u32, Vec<f32>)>,
{
    if rgb.width == 0 || rgb.height == 0 || rgb.rgb.len() != (rgb.width as usize) * (rgb.height as usize) * 3 {
        return Err(AppError::Validation("超分输入图像尺寸或缓冲无效".to_string()));
    }
    if rgb.width <= tile_size && rgb.height <= tile_size {
        let (ow, oh, f) = run_tile(rgb)?;
        validate_tile_scale(requested_scale, rgb.width, rgb.height, ow, oh)?;
        return Ok(ImageBuffer {
            width: ow,
            height: oh,
            rgb: f.into_iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect(),
        });
    }

    let xs = tile_ranges(rgb.width, tile_size, overlap);
    let ys = tile_ranges(rgb.height, tile_size, overlap);
    let (fx0, fx1) = xs[0];
    let (fy0, fy1) = ys[0];
    let first_tile = extract_tile(rgb, fx0, fy0, fx1, fy1);
    let (fow, foh, first_f) = run_tile(&first_tile)?;
    let (actual_sx, actual_sy) = validate_tile_scale(requested_scale, first_tile.width, first_tile.height, fow, foh)?;

    let out_w = (rgb.width as f32 * actual_sx).round().max(1.0) as u32;
    let out_h = (rgb.height as f32 * actual_sy).round().max(1.0) as u32;
    check_output_budget(out_w, out_h)?;
    let mut acc = vec![0.0_f32; (out_w as usize) * (out_h as usize) * 3];
    let mut wsum = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
    let mut first_out = Some((fow, foh, first_f));

    for (yi, &(y0, y1)) in ys.iter().enumerate() {
        for (xi, &(x0, x1)) in xs.iter().enumerate() {
            let (tw, th) = (x1 - x0, y1 - y0);
            let (ow, oh, tile_f) = if xi == 0 && yi == 0 {
                first_out.take().expect("first tile result")
            } else {
                let sub = extract_tile(rgb, x0, y0, x1, y1);
                let res = run_tile(&sub)?;
                let (tsx, tsy) = validate_tile_scale(0, tw, th, res.0, res.1)?;
                if (tsx - actual_sx).abs() / actual_sx > 0.02 || (tsy - actual_sy).abs() / actual_sy > 0.02 {
                    return Err(AppError::Validation("超分各分块输出倍率不一致".to_string()));
                }
                res
            };
            let margin = (overlap as f32 * actual_sx * 0.5).max(1.0);
            let ox0 = if x1 == rgb.width {
                out_w.saturating_sub(ow)
            } else {
                (x0 as f32 * actual_sx).round() as u32
            };
            let oy0 = if y1 == rgb.height {
                out_h.saturating_sub(oh)
            } else {
                (y0 as f32 * actual_sy).round() as u32
            };
            for oy in 0..oh {
                let wy = feather_weight_1d(oy, oh, margin);
                let gy = oy0 + oy;
                if gy >= out_h { continue; }
                for ox in 0..ow {
                    let gx = ox0 + ox;
                    if gx >= out_w { continue; }
                    let w = feather_weight_1d(ox, ow, margin) * wy;
                    let src_i = (oy * ow + ox) as usize;
                    let dst_i = (gy * out_w + gx) as usize;
                    acc[dst_i * 3] += tile_f[src_i * 3] * w;
                    acc[dst_i * 3 + 1] += tile_f[src_i * 3 + 1] * w;
                    acc[dst_i * 3 + 2] += tile_f[src_i * 3 + 2] * w;
                    wsum[dst_i] += w;
                }
            }
        }
    }

    if wsum.iter().any(|&w| w <= 0.0) {
        return Err(AppError::Validation("超分拼缝存在未覆盖的空白像素".to_string()));
    }
    let rgb_out = (0..(out_w as usize * out_h as usize))
        .flat_map(|i| {
            let d = wsum[i].max(1e-6);
            [
                (acc[i * 3] / d).round().clamp(0.0, 255.0) as u8,
                (acc[i * 3 + 1] / d).round().clamp(0.0, 255.0) as u8,
                (acc[i * 3 + 2] / d).round().clamp(0.0, 255.0) as u8,
            ]
        })
        .collect();
    Ok(ImageBuffer { width: out_w, height: out_h, rgb: rgb_out })
}

impl UpscaleEngine for OrtUpscaler {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer> {
        let req = resolve_upscale_scale(scale, self.default_scale);
        upscale_tiled_with(rgb, req, TILE_SIZE, OVERLAP, |tile| self.run_tile(tile))
    }
}
