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

/// ONNX 超分引擎（支持 512px 分块 + 32px 重叠线性羽化拼接，防止大图爆显存）
pub struct OrtUpscaler {
    session: Mutex<Session>,
    default_scale: u8,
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
        let session = build_ort_session(&path, UPSCALE_CUDA_MEM_LIMIT)?;
        Ok(Self {
            session: Mutex::new(session),
            default_scale,
        })
    }

    fn run_tile(&self, tile: &ImageBuffer) -> AppResult<(u32, u32, Vec<f32>)> {
        let (tw, th) = (tile.width as usize, tile.height as usize);
        let mut input = Array4::<f32>::zeros((1, 3, th, tw));
        for y in 0..th {
            for x in 0..tw {
                let idx = (y * tw + x) * 3;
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
        let (oh, ow) = (shape[2] as usize, shape[3] as usize);
        let plane = oh * ow;
        let mut rgb = vec![0.0_f32; plane * 3];
        for i in 0..plane {
            rgb[i * 3] = data[i].clamp(0.0, 1.0) * 255.0;
            rgb[i * 3 + 1] = data[plane + i].clamp(0.0, 1.0) * 255.0;
            rgb[i * 3 + 2] = data[plane * 2 + i].clamp(0.0, 1.0) * 255.0;
        }
        Ok((ow as u32, oh as u32, rgb))
    }
}

fn tile_ranges(total: u32) -> Vec<(u32, u32)> {
    if total <= TILE_SIZE {
        return vec![(0, total)];
    }
    let step = TILE_SIZE - OVERLAP;
    let mut out = Vec::new();
    let mut pos = 0_u32;
    while pos < total {
        let end = (pos + TILE_SIZE).min(total);
        let start = if end - pos < TILE_SIZE { total.saturating_sub(TILE_SIZE) } else { pos };
        out.push((start, end));
        if end == total {
            break;
        }
        pos += step;
    }
    out
}

impl UpscaleEngine for OrtUpscaler {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer> {
        let req_scale = if scale >= 2 { scale } else { self.default_scale } as u32;
        if rgb.width == 0 || rgb.height == 0 {
            return Err(AppError::Validation("超分输入图像尺寸无效".to_string()));
        }
        if rgb.width <= TILE_SIZE && rgb.height <= TILE_SIZE {
            let (ow, oh, f) = self.run_tile(rgb)?;
            return Ok(ImageBuffer {
                width: ow,
                height: oh,
                rgb: f.into_iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect(),
            });
        }
        let xs = tile_ranges(rgb.width);
        let ys = tile_ranges(rgb.height);
        let out_w = rgb.width * req_scale;
        let out_h = rgb.height * req_scale;
        let mut acc = vec![0.0_f32; (out_w as usize) * (out_h as usize) * 3];
        let mut wsum = vec![0.0_f32; (out_w as usize) * (out_h as usize)];

        for &(y0, y1) in &ys {
            for &(x0, x1) in &xs {
                let (tw, th) = (x1 - x0, y1 - y0);
                let mut sub = vec![0_u8; (tw as usize) * (th as usize) * 3];
                for sy in 0..th {
                    let src_off = (((y0 + sy) * rgb.width + x0) * 3) as usize;
                    let dst_off = (sy * tw * 3) as usize;
                    sub[dst_off..dst_off + (tw as usize) * 3].copy_from_slice(&rgb.rgb[src_off..src_off + (tw as usize) * 3]);
                }
                let (ow, oh, tile_f) = self.run_tile(&ImageBuffer { width: tw, height: th, rgb: sub })?;
                let eff_scale_x = ow as f32 / tw as f32;
                let eff_scale_y = oh as f32 / th as f32;
                let margin = (OVERLAP as f32 * eff_scale_x * 0.5).max(1.0);
                let ox0 = (x0 as f32 * eff_scale_x).round() as u32;
                let oy0 = (y0 as f32 * eff_scale_y).round() as u32;
                for oy in 0..oh {
                    let wy = ((oy.min(oh.saturating_sub(1 - oy)) as f32 + 1.0) / margin).min(1.0);
                    for ox in 0..ow {
                        let gx = ox0 + ox;
                        let gy = oy0 + oy;
                        if gx >= out_w || gy >= out_h { continue; }
                        let wx = ((ox.min(ow.saturating_sub(1 - ox)) as f32 + 1.0) / margin).min(1.0);
                        let w = wx * wy;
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
}
