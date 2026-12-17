use std::sync::Mutex;

use image::RgbImage;
use ndarray::{Array1, Array2, Array3, Array4, ArrayD, ArrayView3, ArrayView4, ArrayViewD, Ix3, Ix4, IxDyn};
use ort::session::{Session, SessionOutputs};
use ort::value::TensorRef;
use tokenizers::Tokenizer;

use crate::ai::ocr_hayai_v27_batch::{recognize_batch_dynamic, session_input_has_dynamic_axis};
use crate::ai::ocr_rope::{build_mrope_pair, build_prefill_mask};
#[cfg(feature = "cuda")]
use crate::ai::ort_util::build_ort_session_with_cuda_flag;
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{ImageBuffer, OcrEngine};
use crate::error::{AppError, AppResult};

pub const PATCH_SIZE: u32 = 16;
pub const BOS_TOKEN_ID: i64 = 16001;
pub const EOS_TOKEN_ID: i64 = 16002;
pub const PAD_TOKEN_ID: i64 = 16000;

/// Hayai OCR v2.7 Supernova 适配器（NaFlex 动态切片 + DepthFusion + 2D mRoPE + KV-Cache + 动态批处理）
pub struct HayaiOcrV27 {
    pub(crate) vision: Mutex<Session>,
    pub(crate) decoder: Mutex<Session>,
    pub(crate) tokenizer: Tokenizer,
    pub(crate) max_patches: u32,
    pub(crate) min_patches: u32,
    pub(crate) max_new_tokens: usize,
    pub(crate) text_rope_offset: f32,
    pub(crate) vision_dynamic_batch: bool,
    pub(crate) decoder_dynamic_batch: bool,
    #[cfg(feature = "cuda")]
    pub(crate) decoder_on_cuda: bool,
    pub(crate) max_batch_size: usize,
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

pub(crate) fn patchify_crop(crop: &ImageBuffer, max_patches: u32, min_patches: u32) -> AppResult<(Array2<f32>, u32, u32)> {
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
    let mut tensor = Array2::<f32>::zeros((n_patches, 768));
    let ps = PATCH_SIZE as usize;
    for py in 0..nh as usize {
        for px in 0..nw as usize {
            let patch_idx = py * (nw as usize) + px;
            let mut offset = 0usize;
            for dy in 0..ps {
                for dx in 0..ps {
                    let p = img.get_pixel((px * ps + dx) as u32, (py * ps + dy) as u32).0;
                    tensor[[patch_idx, offset]] = p[0] as f32 * (2.0 / 255.0) - 1.0;
                    tensor[[patch_idx, offset + 1]] = p[1] as f32 * (2.0 / 255.0) - 1.0;
                    tensor[[patch_idx, offset + 2]] = p[2] as f32 * (2.0 / 255.0) - 1.0;
                    offset += 3;
                }
            }
        }
    }
    Ok((tensor, nh, nw))
}

pub(crate) fn extract_f32<'a>(outs: &'a SessionOutputs<'_>, key: &str) -> AppResult<ArrayViewD<'a, f32>> {
    outs.get(key)
        .ok_or_else(|| AppError::Validation(format!("Hayai v2.7 输出缺少张量: {key}")))?
        .try_extract_array::<f32>()
        .map_err(|e| AppError::Validation(e.to_string()))
}

pub(crate) fn run_decoder_step(
    ds: &mut Session,
    vision: ArrayView3<'_, f32>,
    depth_res: ArrayViewD<'_, f32>,
    tokens: &Array2<i64>,
    cos: &Array3<f32>,
    sin: &Array3<f32>,
    mask: &Array4<f32>,
    past: &ArrayD<f32>,
    stage: &str,
) -> AppResult<(ArrayD<f32>, ArrayD<f32>)> {
    let outs = ds.run(ort::inputs![
        "vision" => TensorRef::from_array_view(vision).map_err(|e| AppError::Validation(e.to_string()))?,
        "depth_res" => TensorRef::from_array_view(depth_res).map_err(|e| AppError::Validation(e.to_string()))?,
        "tokens" => TensorRef::from_array_view(tokens.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        "cos" => TensorRef::from_array_view(cos.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        "sin" => TensorRef::from_array_view(sin.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        "mask" => TensorRef::from_array_view(mask.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        "past" => TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
    ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 {stage} 失败: {e}")))?;
    Ok((extract_f32(&outs, "logits")?.to_owned(), extract_f32(&outs, "present")?.to_owned()))
}

pub(crate) fn argmax_last_logit(logits: &ArrayViewD<'_, f32>) -> i64 {
    let mut best_idx: Option<usize> = None;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &v) in logits.iter().enumerate() {
        if best_idx.is_none() || (!v.is_nan() && (best_val.is_nan() || v > best_val)) {
            best_val = v;
            best_idx = Some(i);
        }
    }
    best_idx.map(|i| i as i64).unwrap_or(EOS_TOKEN_ID)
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
        let max_patches = (info.input.as_ref().and_then(|v| v.get("max_patches")).and_then(|v| v.as_u64()).unwrap_or(384) as u32).clamp(64, 1024);
        let min_patches = (info.input.as_ref().and_then(|v| v.get("min_patches")).and_then(|v| v.as_u64()).unwrap_or(64) as u32).clamp(16, max_patches);
        let max_new_tokens = (info.defaults.as_ref().and_then(|v| v.get("max_new_tokens")).and_then(|v| v.as_u64()).unwrap_or(256) as usize).clamp(16, 1024);
        let text_rope_offset = info.defaults.as_ref().and_then(|v| v.get("text_rope_offset")).and_then(|v| v.as_f64()).unwrap_or(64.0) as f32;
        let raw_bs = info.defaults.as_ref().and_then(|v| v.get("max_batch_size")).and_then(|v| v.as_u64()).unwrap_or(16) as usize;
        let max_batch_size = if raw_bs <= 1 { 1 } else { raw_bs.max(16).min(32) };

        let tokenizer = Tokenizer::from_file(&tok_path)
            .map_err(|e| AppError::Validation(format!("加载 Hayai v2.7 tokenizer 失败: {e}")))?;
        let vision = build_ort_session(&vision_path, 1_500_000_000)?;
        #[cfg(feature = "cuda")]
        let (decoder, decoder_on_cuda) = build_ort_session_with_cuda_flag(&decoder_path, 1_500_000_000)?;
        #[cfg(not(feature = "cuda"))]
        let decoder = build_ort_session(&decoder_path, 1_500_000_000)?;
        let vision_dynamic_batch = session_input_has_dynamic_axis(&vision, "pixel_values", 0);
        let decoder_dynamic_batch = ["vision", "tokens", "cos", "sin", "mask"]
            .iter()
            .all(|name| session_input_has_dynamic_axis(&decoder, name, 0))
            && ["depth_res", "past"]
                .iter()
                .all(|name| session_input_has_dynamic_axis(&decoder, name, 1));
        Ok(Self {
            vision: Mutex::new(vision), decoder: Mutex::new(decoder), tokenizer,
            max_patches, min_patches, max_new_tokens, text_rope_offset,
            vision_dynamic_batch, decoder_dynamic_batch,
            #[cfg(feature = "cuda")]
            decoder_on_cuda,
            max_batch_size,
        })
    }

    pub(crate) fn decode_single_vision(
        &self, ds: &mut Session, vis_emb: ArrayView3<'_, f32>, depth_res: ArrayView4<'_, f32>, wo: usize, m_vis: usize,
    ) -> AppResult<String> {
        let (mut cos, mut sin) = (Array3::<f32>::zeros((1, m_vis + 1, 32)), Array3::<f32>::zeros((1, m_vis + 1, 32)));
        for idx in 0..m_vis {
            let (c, s) = build_mrope_pair((idx / wo) as f32, (idx % wo) as f32);
            cos.slice_mut(ndarray::s![0, idx, ..]).assign(&Array1::from_vec(c.to_vec()));
            sin.slice_mut(ndarray::s![0, idx, ..]).assign(&Array1::from_vec(s.to_vec()));
        }
        let (bc, bs) = build_mrope_pair(self.text_rope_offset, self.text_rope_offset);
        cos.slice_mut(ndarray::s![0, m_vis, ..]).assign(&Array1::from_vec(bc.to_vec()));
        sin.slice_mut(ndarray::s![0, m_vis, ..]).assign(&Array1::from_vec(bs.to_vec()));

        #[cfg(feature = "cuda")]
        if self.decoder_on_cuda {
            if let Ok(mut seqs) = crate::ai::ocr_hayai_v27_iobind::decode_batch_cuda_iobind(
                ds, vis_emb.to_owned(), depth_res.to_owned(), cos.clone(), sin.clone(),
                &[m_vis], m_vis, self.max_new_tokens, self.text_rope_offset,
            ) {
                let ids = seqs.pop().unwrap_or_default();
                return Ok(self.tokenizer.decode(&ids, true).map_err(|e| AppError::Validation(format!("Hayai v2.7 decode text 失败: {e}")))?.trim().to_string());
            }
        }

        let mask0 = build_prefill_mask(m_vis);
        let tok0 = Array2::from_elem((1, 1), BOS_TOKEN_ID);
        let empty_past = ArrayD::<f32>::zeros(IxDyn(&[24, 1, 2, 0, 64]));
        let (logits0, mut past) = run_decoder_step(ds, vis_emb, depth_res.into_dyn(), &tok0, &cos, &sin, &mask0, &empty_past, "prefill")?;
        let mut next_tok = argmax_last_logit(&logits0.view());
        let (vis_empty, dep_empty) = (Array3::<f32>::zeros((1, 0, 512)), ArrayD::<f32>::zeros(IxDyn(&[12, 1, 0, 512])));
        let mut generated = Vec::<u32>::new();
        for step in 1..=self.max_new_tokens {
            if next_tok == EOS_TOKEN_ID || next_tok == PAD_TOKEN_ID { break; }
            generated.push(next_tok as u32);
            if step == self.max_new_tokens { break; }
            let tok_step = Array2::from_elem((1, 1), next_tok);
            let (sc, ss) = build_mrope_pair(self.text_rope_offset + step as f32, self.text_rope_offset + step as f32);
            let cos_s = Array3::from_shape_vec((1, 1, 32), sc.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
            let sin_s = Array3::from_shape_vec((1, 1, 32), ss.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
            let mask_s = Array4::<f32>::zeros((1, 1, 1, past.shape().get(3).copied().unwrap_or(0) + 1));
            let (logits_s, next_past) = run_decoder_step(ds, vis_empty.view(), dep_empty.view(), &tok_step, &cos_s, &sin_s, &mask_s, &past, "decode")?;
            next_tok = argmax_last_logit(&logits_s.view());
            past = next_past;
        }
        Ok(self.tokenizer.decode(&generated, true).map_err(|e| AppError::Validation(format!("Hayai v2.7 decode text 失败: {e}")))?.trim().to_string())
    }

    fn recognize_one(&self, crop: &ImageBuffer) -> AppResult<String> {
        let (patches_2d, nh, nw) = patchify_crop(crop, self.max_patches, self.min_patches)?;
        let pixel_values = patches_2d.insert_axis(ndarray::Axis(0));
        let grid = Array1::from_vec(vec![nh as i64, nw as i64]);
        let (vis_emb, depth_res) = {
            let mut vs = self.vision.lock().map_err(|_| AppError::Channel("Hayai v2.7 vision 锁异常".to_string()))?;
            let pv_ref = TensorRef::from_array_view(pixel_values.view()).map_err(|e| AppError::Validation(e.to_string()))?;
            let grid_ref = TensorRef::from_array_view(grid.view()).map_err(|e| AppError::Validation(e.to_string()))?;
            let outs = vs.run(ort::inputs!["pixel_values" => pv_ref, "grid" => grid_ref])
                .map_err(|e| AppError::Validation(format!("Hayai v2.7 vision 推理失败: {e}")))?;
            let ve = extract_f32(&outs, "vis_emb")?.to_owned().into_dimensionality::<Ix3>().map_err(|e| AppError::Validation(e.to_string()))?;
            let dr = extract_f32(&outs, "depth_res")?.to_owned().into_dimensionality::<Ix4>().map_err(|e| AppError::Validation(e.to_string()))?;
            (ve, dr)
        };
        let (ho, wo) = ((nh as usize).div_ceil(2), (nw as usize).div_ceil(2));
        let mut ds = self.decoder.lock().map_err(|_| AppError::Channel("Hayai v2.7 decoder 锁异常".to_string()))?;
        self.decode_single_vision(&mut ds, vis_emb.view(), depth_res.view(), wo, ho * wo)
    }
}

impl OcrEngine for HayaiOcrV27 {
    fn supports_cross_page_batch(&self) -> bool {
        self.max_batch_size > 1 && (self.vision_dynamic_batch || self.decoder_dynamic_batch)
    }

    fn recognize_batch(&self, crops: &[ImageBuffer], lang: &str) -> AppResult<Vec<String>> {
        Ok(self.recognize_batch_checked(crops, lang)?.into_iter().map(|r| r.unwrap_or_default()).collect())
    }

    fn recognize_batch_checked(&self, crops: &[ImageBuffer], _lang: &str) -> AppResult<Vec<Result<String, String>>> {
        let mut results: Vec<Result<String, String>> = crops.iter().map(|c| {
            if c.width == 0 || c.height == 0 || c.rgb.is_empty() { Err("空白裁剪区域".to_string()) } else { Ok(String::new()) }
        }).collect();
        let valid_count = results.iter().filter(|r| r.is_ok()).count();
        if valid_count == 0 { return Ok(results); }
        if valid_count > 1 && self.max_batch_size > 1 && (self.vision_dynamic_batch || self.decoder_dynamic_batch) {
            recognize_batch_dynamic(self, crops, &mut results)?;
            return Ok(results);
        }
        for (i, crop) in crops.iter().enumerate() {
            if results[i].is_err() { continue; }
            if let Err(e) = self.recognize_one(crop).map(|txt| results[i] = Ok(txt)) {
                eprintln!("[ocr] Hayai v2.7 第 {i} 框识别失败: {e}");
                results[i] = Err(e.to_string());
            }
        }
        Ok(results)
    }
}
