use std::path::Path;
use std::sync::Mutex;

use image::RgbImage;
use ndarray::{Array1, Array2, Array3, Array4, Array5};
use ort::session::Session;
use ort::value::TensorRef;
use tokenizers::Tokenizer;

use crate::ai::ocr_rope::{
    build_mrope_pair, build_prefill_mask, pixel_unshuffle_2x2, prepare_naflex_patches,
    replicate_pad_features,
};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{ImageBuffer, OcrEngine};
use crate::error::{AppError, AppResult};

const BOS_TOKEN: i64 = 16001;
const EOS_TOKEN: i64 = 16002;
const DEFAULT_MAX_DECODE_STEPS: usize = 256;

/// `defaults.max_new_tokens` 钳制到 64..=1024：异常值会让 OCR 阶段长时间不返回
pub(crate) fn clamp_max_new_tokens(raw: Option<u64>) -> usize {
    raw.unwrap_or(DEFAULT_MAX_DECODE_STEPS as u64).clamp(64, 1024) as usize
}

pub struct HayaiOcr {
    vision: Mutex<Session>,
    decoder: Mutex<Session>,
    tokenizer: Tokenizer,
    max_decode_steps: usize,
    text_rope_offset: f32,
}

impl HayaiOcr {
    /// 按 model.json 动态加载 Hayai v2.5 ONNX 模型文件与参数
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let vis_path = resolve_plugin_file(info, "vision", "", "hayai-ocr-vision.onnx");
        let dec_path = resolve_plugin_file(info, "decoder", "", "hayai-ocr-decoder.onnx");
        let tok_path = resolve_plugin_file(info, "tokenizer", "", "hayai-ocr-tokenizer.json");
        let max_steps = clamp_max_new_tokens(info.defaults.as_ref().and_then(|v| v.get("max_new_tokens")).and_then(|v| v.as_u64()));
        let offset = info
            .defaults
            .as_ref()
            .and_then(|v| v.get("text_rope_offset"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0) as f32;
        Self::load_files(&vis_path, &dec_path, &tok_path, max_steps, offset)
    }

    fn load_files(
        vis_path: &Path,
        dec_path: &Path,
        tok_path: &Path,
        max_decode_steps: usize,
        text_rope_offset: f32,
    ) -> AppResult<Self> {
        for p in [vis_path, dec_path, tok_path] {
            if !p.is_file() {
                return Err(AppError::NotFound(format!("缺少 OCR 文件: {}", p.display())));
            }
        }
        let vision = build_ort_session(vis_path, 1_200_000_000)?;
        let decoder = build_ort_session(dec_path, 1_200_000_000)?;
        let tokenizer = Tokenizer::from_file(tok_path)
            .map_err(|e| AppError::Validation(format!("加载分词器失败: {e}")))?;

        Ok(Self {
            vision: Mutex::new(vision),
            decoder: Mutex::new(decoder),
            tokenizer,
            max_decode_steps,
            text_rope_offset,
        })
    }

    fn recognize_one(&self, crop: &ImageBuffer) -> AppResult<String> {
        let rgb = RgbImage::from_raw(crop.width, crop.height, crop.rgb.clone())
            .ok_or_else(|| AppError::Validation("OCR 裁剪图像尺寸无效".to_string()))?;
        let prep = prepare_naflex_patches(&rgb);
        let p_grid = Array1::from_vec(vec![prep.grid_rows as i64, prep.grid_cols as i64]);
        let pix_3d = prep
            .patches
            .into_shape_with_order((1, prep.grid_rows * prep.grid_cols, 768))
            .map_err(|e| AppError::Validation(format!("重排 vision 输入失败: {e}")))?;

        let vis_feats: Vec<f32> = {
            let mut vs = self
                .vision
                .lock()
                .map_err(|_| AppError::Channel("OCR Vision 锁异常".to_string()))?;
            let g_in = TensorRef::from_array_view(p_grid.view())
                .map_err(|e| AppError::Validation(e.to_string()))?;
            let p_in = TensorRef::from_array_view(pix_3d.view())
                .map_err(|e| AppError::Validation(e.to_string()))?;
            let outs = vs
                .run(ort::inputs![g_in, p_in])
                .map_err(|e| AppError::Validation(format!("OCR Vision 推理失败: {e}")))?;
            if outs.len() < 1 {
                return Err(AppError::Validation("OCR Vision 输出为空".to_string()));
            }
            let arr = outs[0]
                .try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(e.to_string()))?;
            arr.iter().copied().collect()
        };

        let (padded_feats, pad_r, pad_c) = replicate_pad_features(&vis_feats, prep.grid_rows, prep.grid_cols);
        let out_r = pad_r / 2;
        let out_c = pad_c / 2;
        let m_vis = out_r * out_c;
        let unshuffled = pixel_unshuffle_2x2(&padded_feats, pad_r, pad_c);
        let vis_in = Array3::from_shape_vec((1, m_vis, 3072), unshuffled)
            .map_err(|e| AppError::Validation(e.to_string()))?;

        let mut cos_arr = Array3::<f32>::zeros((1, m_vis + 1, 32));
        let mut sin_arr = Array3::<f32>::zeros((1, m_vis + 1, 32));
        for r in 0..out_r {
            for c in 0..out_c {
                let idx = r * out_c + c;
                let (cr, sr) = build_mrope_pair(r as f32, c as f32);
                for k in 0..32 {
                    cos_arr[[0, idx, k]] = cr[k];
                    sin_arr[[0, idx, k]] = sr[k];
                }
            }
        }
        let (bos_c, bos_s) = build_mrope_pair(self.text_rope_offset, self.text_rope_offset);
        for k in 0..32 {
            cos_arr[[0, m_vis, k]] = bos_c[k];
            sin_arr[[0, m_vis, k]] = bos_s[k];
        }

        let tokens_init = Array2::from_shape_vec((1, 1), vec![BOS_TOKEN])
            .map_err(|e| AppError::Validation(e.to_string()))?;
        let mask_init = build_prefill_mask(m_vis);
        let mut past = Array5::<f32>::zeros((24, 1, 2, 0, 64));

        let mut dec = self
            .decoder
            .lock()
            .map_err(|_| AppError::Channel("OCR Decoder 锁异常".to_string()))?;

        let mut generated: Vec<u32> = Vec::new();
        let mut cur_token = {
            let outs = dec
                .run(ort::inputs![
                    TensorRef::from_array_view(vis_in.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(tokens_init.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(cos_arr.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(sin_arr.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(mask_init.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                ])
                .map_err(|e| AppError::Validation(format!("OCR Decoder prefill 失败: {e}")))?;
            if outs.len() < 2 {
                return Err(AppError::Validation("OCR Decoder 输出数量不足，需要 logits 与 past".to_string()));
            }

            let logits = outs[0]
                .try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(e.to_string()))?;
            past = outs[1]
                .try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(e.to_string()))?
                .to_owned()
                .into_dimensionality::<ndarray::Ix5>()
                .map_err(|e| AppError::Validation(e.to_string()))?;
            argmax_1d(logits.as_slice().unwrap_or(&[])) as i64
        };

        let empty_vis = Array3::<f32>::zeros((1, 0, 3072));
        for step in 1..self.max_decode_steps {
            if cur_token == EOS_TOKEN || cur_token < 0 {
                break;
            }
            generated.push(cur_token as u32);
            let past_len = past.shape()[3];
            let tok = Array2::from_shape_vec((1, 1), vec![cur_token])
                .map_err(|e| AppError::Validation(e.to_string()))?;
            let pos = self.text_rope_offset + step as f32;
            let (tc, ts) = build_mrope_pair(pos, pos);
            let cos_step = Array3::from_shape_vec((1, 1, 32), tc.to_vec())
                .map_err(|e| AppError::Validation(e.to_string()))?;
            let sin_step = Array3::from_shape_vec((1, 1, 32), ts.to_vec())
                .map_err(|e| AppError::Validation(e.to_string()))?;
            let mask_step = Array4::<f32>::zeros((1, 1, 1, past_len + 1));

            let outs = dec
                .run(ort::inputs![
                    TensorRef::from_array_view(empty_vis.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(tok.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(cos_step.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(sin_step.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(mask_step.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                    TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
                ])
                .map_err(|e| AppError::Validation(format!("OCR Decoder step {step} 失败: {e}")))?;
            if outs.len() < 2 {
                return Err(AppError::Validation("OCR Decoder 输出数量不足，需要 logits 与 past".to_string()));
            }

            let logits = outs[0]
                .try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(e.to_string()))?;
            past = outs[1]
                .try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(e.to_string()))?
                .to_owned()
                .into_dimensionality::<ndarray::Ix5>()
                .map_err(|e| AppError::Validation(e.to_string()))?;
            cur_token = argmax_1d(logits.as_slice().unwrap_or(&[])) as i64;
        }

        let text = self
            .tokenizer
            .decode(&generated, true)
            .map_err(|e| AppError::Validation(format!("分词解码失败: {e}")))?;
        Ok(text.trim().to_string())
    }
}

fn argmax_1d(slice: &[f32]) -> usize {
    let mut best_idx = 0;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &v) in slice.iter().enumerate() {
        if v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    best_idx
}

impl OcrEngine for HayaiOcr {
    fn recognize_batch(&self, crops: &[ImageBuffer], lang: &str) -> AppResult<Vec<String>> {
        Ok(self
            .recognize_batch_checked(crops, lang)?
            .into_iter()
            .map(|r| r.unwrap_or_default())
            .collect())
    }

    fn recognize_batch_checked(&self, crops: &[ImageBuffer], _lang: &str) -> AppResult<Vec<Result<String, String>>> {
        let mut results = Vec::with_capacity(crops.len());
        for (i, crop) in crops.iter().enumerate() {
            if crop.width == 0 || crop.height == 0 || crop.rgb.is_empty() {
                results.push(Err("空白裁剪区域".to_string()));
                continue;
            }
            match self.recognize_one(crop) {
                Ok(txt) => results.push(Ok(txt)),
                Err(e) => {
                    eprintln!("[ocr] Hayai v2.5 第 {i} 框识别失败: {e}");
                    results.push(Err(e.to_string()));
                }
            }
        }
        Ok(results)
    }
}
