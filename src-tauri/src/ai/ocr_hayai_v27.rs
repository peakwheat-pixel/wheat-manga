use std::sync::Mutex;

use image::RgbImage;
use ndarray::{Array1, Array2, Array3, Array4, ArrayD, IxDyn};
use ort::session::Session;
use ort::value::TensorRef;
use tokenizers::Tokenizer;

use crate::ai::ocr_rope::{build_mrope_pair, build_prefill_mask};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{ImageBuffer, OcrEngine};
use crate::error::{AppError, AppResult};

const PATCH_SIZE: u32 = 16;
const BOS_TOKEN_ID: i64 = 16001;
const EOS_TOKEN_ID: i64 = 16002;
const PAD_TOKEN_ID: i64 = 16000;

/// Hayai OCR v2.7 Supernova 适配器（NaFlex 动态切片 + DepthFusion + 2D mRoPE + KV-Cache）
pub struct HayaiOcrV27 {
    vision: Mutex<Session>,
    decoder: Mutex<Session>,
    tokenizer: Tokenizer,
    max_patches: u32,
    min_patches: u32,
    max_new_tokens: usize,
    text_rope_offset: f32,
}

/// 按 `processing_hayai.py::_naflex_target_size` 二分计算对齐 16 的目标宽高与 patch 网格
pub(crate) fn naflex_target_size(
    height: u32,
    width: u32,
    max_patches: u32,
    patch_size: u32,
    min_patches: u32,
    max_scale: f32,
) -> (u32, u32, u32, u32) {
    let h = height.max(1) as f64;
    let w = width.max(1) as f64;
    let ps = patch_size as f64;
    let (mut s_min, mut s_max) = (1e-5_f64, max_scale as f64);
    while (s_max - s_min) >= 1e-5 {
        let s = 0.5 * (s_min + s_max);
        let th = ((h * s / ps).ceil() as u32 * patch_size).max(patch_size);
        let tw = ((w * s / ps).ceil() as u32 * patch_size).max(patch_size);
        if (th / patch_size) * (tw / patch_size) <= max_patches {
            s_min = s;
        } else {
            s_max = s;
        }
    }
    let mut th = ((h * s_min / ps).ceil() as u32 * patch_size).max(patch_size);
    let mut tw = ((w * s_min / ps).ceil() as u32 * patch_size).max(patch_size);
    let (mut nh, mut nw) = (th / patch_size, tw / patch_size);

    if nh * nw < min_patches {
        let (mut l, mut r) = (s_min, 100.0_f64);
        let target_min = min_patches.min(max_patches);
        while (r - l) >= 1e-5 {
            let s = 0.5 * (l + r);
            let cth = ((h * s / ps).ceil() as u32 * patch_size).max(patch_size);
            let ctw = ((w * s / ps).ceil() as u32 * patch_size).max(patch_size);
            if (cth / patch_size) * (ctw / patch_size) <= target_min {
                l = s;
            } else {
                r = s;
            }
        }
        th = ((h * l / ps).ceil() as u32 * patch_size).max(patch_size);
        tw = ((w * l / ps).ceil() as u32 * patch_size).max(patch_size);
        nh = th / patch_size;
        nw = tw / patch_size;
    }
    (th, tw, nh, nw)
}

fn patchify_crop(crop: &ImageBuffer, max_patches: u32, min_patches: u32) -> AppResult<(Array3<f32>, u32, u32)> {
    let raw = RgbImage::from_raw(crop.width, crop.height, crop.rgb.clone())
        .ok_or_else(|| AppError::Validation("OCR 裁剪图像缓冲区尺寸不匹配".to_string()))?;
    let (th, tw, nh, nw) = naflex_target_size(crop.height, crop.width, max_patches, PATCH_SIZE, min_patches, 4.0);
    let owned = if tw != crop.width || th != crop.height {
        Some(crate::ai::resize_util::resize_rgb_bilinear_aa_u8(&raw, tw, th))
    } else {
        None
    };
    let img = owned.as_ref().unwrap_or(&raw);
    let n_patches = (nh * nw) as usize;
    let mut tensor = Array3::<f32>::zeros((1, n_patches, 768));
    let ps = PATCH_SIZE as usize;
    for py in 0..nh as usize {
        for px in 0..nw as usize {
            let patch_idx = py * (nw as usize) + px;
            let mut offset = 0usize;
            for dy in 0..ps {
                for dx in 0..ps {
                    let p = img.get_pixel((px * ps + dx) as u32, (py * ps + dy) as u32).0;
                    tensor[[0, patch_idx, offset]] = p[0] as f32 * (2.0 / 255.0) - 1.0;
                    tensor[[0, patch_idx, offset + 1]] = p[1] as f32 * (2.0 / 255.0) - 1.0;
                    tensor[[0, patch_idx, offset + 2]] = p[2] as f32 * (2.0 / 255.0) - 1.0;
                    offset += 3;
                }
            }
        }
    }
    Ok((tensor, nh, nw))
}

fn argmax_last_logit(logits: &ndarray::ArrayViewD<'_, f32>) -> i64 {
    logits
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i as i64)
        .unwrap_or(EOS_TOKEN_ID)
}

impl HayaiOcrV27 {
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let vision_path = resolve_plugin_file(info, "vision", ".onnx", "hayai-ocr-vision.onnx");
        let decoder_path = resolve_plugin_file(info, "decoder", ".onnx", "hayai-ocr-decoder.onnx");
        let tok_path = resolve_plugin_file(info, "tokenizer", ".json", "hayai-ocr-tokenizer.json");
        for (label, p) in [("vision", &vision_path), ("decoder", &decoder_path), ("tokenizer", &tok_path)] {
            if !p.is_file() {
                return Err(AppError::NotFound(format!("缺少 Hayai v2.7 {label} 文件: {}", p.display())));
            }
        }
        let max_patches = info.input.as_ref().and_then(|v| v.get("max_patches")).and_then(|v| v.as_u64()).unwrap_or(384) as u32;
        let min_patches = info.input.as_ref().and_then(|v| v.get("min_patches")).and_then(|v| v.as_u64()).unwrap_or(64) as u32;
        let max_new_tokens = info.defaults.as_ref().and_then(|v| v.get("max_new_tokens")).and_then(|v| v.as_u64()).unwrap_or(256) as usize;
        let text_rope_offset = info.defaults.as_ref().and_then(|v| v.get("text_rope_offset")).and_then(|v| v.as_f64()).unwrap_or(64.0) as f32;

        let tokenizer = Tokenizer::from_file(&tok_path)
            .map_err(|e| AppError::Validation(format!("加载 Hayai v2.7 tokenizer 失败: {e}")))?;
        let vision = build_ort_session(&vision_path, 1_500_000_000)?;
        let decoder = build_ort_session(&decoder_path, 1_500_000_000)?;
        Ok(Self {
            vision: Mutex::new(vision),
            decoder: Mutex::new(decoder),
            tokenizer,
            max_patches: max_patches.max(64),
            min_patches: min_patches.max(16),
            max_new_tokens: max_new_tokens.max(16),
            text_rope_offset,
        })
    }

    fn recognize_one(&self, crop: &ImageBuffer) -> AppResult<String> {
        let (pixel_values, nh, nw) = patchify_crop(crop, self.max_patches, self.min_patches)?;
        let grid = Array1::from_vec(vec![nh as i64, nw as i64]);
        let (vis_emb, depth_res) = {
            let mut vs = self.vision.lock().map_err(|_| AppError::Channel("Hayai v2.7 vision 锁异常".to_string()))?;
            let pv_ref = TensorRef::from_array_view(pixel_values.view()).map_err(|e| AppError::Validation(e.to_string()))?;
            let grid_ref = TensorRef::from_array_view(grid.view()).map_err(|e| AppError::Validation(e.to_string()))?;
            let outs = vs.run(ort::inputs!["pixel_values" => pv_ref, "grid" => grid_ref])
                .map_err(|e| AppError::Validation(format!("Hayai v2.7 vision 推理失败: {e}")))?;
            let ve = outs["vis_emb"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
            let dr = outs["depth_res"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
            (ve, dr)
        };

        let ho = (nh as usize).div_ceil(2);
        let wo = (nw as usize).div_ceil(2);
        let m_vis = ho * wo;
        let mut cos = Array3::<f32>::zeros((1, m_vis + 1, 32));
        let mut sin = Array3::<f32>::zeros((1, m_vis + 1, 32));
        for idx in 0..m_vis {
            let (c, s) = build_mrope_pair((idx / wo) as f32, (idx % wo) as f32);
            cos.slice_mut(ndarray::s![0, idx, ..]).assign(&Array1::from_vec(c.to_vec()));
            sin.slice_mut(ndarray::s![0, idx, ..]).assign(&Array1::from_vec(s.to_vec()));
        }
        let (bc, bs) = build_mrope_pair(self.text_rope_offset, self.text_rope_offset);
        cos.slice_mut(ndarray::s![0, m_vis, ..]).assign(&Array1::from_vec(bc.to_vec()));
        sin.slice_mut(ndarray::s![0, m_vis, ..]).assign(&Array1::from_vec(bs.to_vec()));

        let mask0 = build_prefill_mask(m_vis);
        let tok0 = Array2::from_elem((1, 1), BOS_TOKEN_ID);
        let empty_past = ArrayD::<f32>::zeros(IxDyn(&[24, 1, 2, 0, 64]));

        let mut ds = self.decoder.lock().map_err(|_| AppError::Channel("Hayai v2.7 decoder 锁异常".to_string()))?;
        let (mut next_tok, mut past) = {
            let outs = ds.run(ort::inputs![
                "vision" => TensorRef::from_array_view(vis_emb.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "depth_res" => TensorRef::from_array_view(depth_res.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "tokens" => TensorRef::from_array_view(tok0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "cos" => TensorRef::from_array_view(cos.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "sin" => TensorRef::from_array_view(sin.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "mask" => TensorRef::from_array_view(mask0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "past" => TensorRef::from_array_view(empty_past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 prefill 失败: {e}")))?;
            let logits = outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?;
            let present = outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
            (argmax_last_logit(&logits), present)
        };

        let vis_empty = Array3::<f32>::zeros((1, 0, 512));
        let dep_empty = ArrayD::<f32>::zeros(IxDyn(&[12, 1, 0, 512]));
        let mut generated = Vec::<u32>::new();
        for step in 1..=self.max_new_tokens {
            if next_tok == EOS_TOKEN_ID || next_tok == PAD_TOKEN_ID {
                break;
            }
            generated.push(next_tok as u32);
            if step == self.max_new_tokens { break; }
            let tok_step = Array2::from_elem((1, 1), next_tok);
            let (sc, ss) = build_mrope_pair(self.text_rope_offset + step as f32, self.text_rope_offset + step as f32);
            let cos_s = Array3::from_shape_vec((1, 1, 32), sc.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
            let sin_s = Array3::from_shape_vec((1, 1, 32), ss.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
            let kv_len = past.shape().get(3).copied().unwrap_or(0);
            let mask_s = Array4::<f32>::zeros((1, 1, 1, kv_len + 1));

            let outs = ds.run(ort::inputs![
                "vision" => TensorRef::from_array_view(vis_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "depth_res" => TensorRef::from_array_view(dep_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "tokens" => TensorRef::from_array_view(tok_step.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "cos" => TensorRef::from_array_view(cos_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "sin" => TensorRef::from_array_view(sin_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "mask" => TensorRef::from_array_view(mask_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                "past" => TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 decode 失败: {e}")))?;
            let logits = outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?;
            past = outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
            next_tok = argmax_last_logit(&logits);
        }

        let decoded = self.tokenizer.decode(&generated, true)
            .map_err(|e| AppError::Validation(format!("Hayai v2.7 decode text 失败: {e}")))?;
        Ok(decoded.trim().to_string())
    }
}

impl OcrEngine for HayaiOcrV27 {
    fn recognize_batch(&self, crops: &[ImageBuffer], lang: &str) -> AppResult<Vec<String>> {
        Ok(self
            .recognize_batch_checked(crops, lang)?
            .into_iter()
            .map(|r| r.unwrap_or_default())
            .collect())
    }

    // 导出的 ONNX 是单样本图（vision 包装器把批维写死为 1，grid 为单图的 [2]），所以只能逐框推理。
    // 真正的批处理要先改 tools/model-bench/export_hayai_v27.py 导出带批维的图，并用真实模型对拍通过后再启用
    fn recognize_batch_checked(&self, crops: &[ImageBuffer], _lang: &str) -> AppResult<Vec<Result<String, String>>> {
        let mut results = Vec::with_capacity(crops.len());
        for (i, crop) in crops.iter().enumerate() {
            if crop.width == 0 || crop.height == 0 || crop.rgb.is_empty() {
                results.push(Err("空白裁剪区域".to_string()));
            } else {
                match self.recognize_one(crop) {
                    Ok(txt) => results.push(Ok(txt)),
                    Err(e) => {
                        eprintln!("[ocr] Hayai v2.7 第 {i} 框识别失败: {e}");
                        results.push(Err(e.to_string()));
                    }
                }
            }
        }
        Ok(results)
    }
}
