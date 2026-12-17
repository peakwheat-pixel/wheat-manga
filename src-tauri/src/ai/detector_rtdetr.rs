use std::sync::Mutex;

use image::RgbImage;
use ndarray::{Array2, Array4};
use ort::session::Session;
use ort::value::TensorRef;

use crate::ai::detector_post::{
    check_rtdetr_output_shapes, clamp_tile_overlap, compute_vertical_tiles, nms_candidates,
    sort_regions_reading_order, RawCandidate,
};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::resolve_plugin_file;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::ai::registry::ModelPluginInfo;
use crate::error::{AppError, AppResult};

const DEFAULT_SIZE: u32 = 640;

/// `model.json` 的 `input.size` 钳制到 320..=2048：异常值（如 16384）会让显存暴涨
pub fn resolve_input_size(inp: Option<&serde_json::Value>) -> u32 {
    inp.and_then(|v| v.get("size")).and_then(|v| v.as_u64()).unwrap_or(DEFAULT_SIZE as u64).clamp(320, 2048) as u32
}

pub(crate) fn resolve_tiling_ratio(inp: Option<&serde_json::Value>) -> f32 {
    inp.and_then(|v| v.get("dynamic_tiling_ratio"))
        .and_then(|v| v.as_f64())
        .filter(|ratio| (1.5..=64.0).contains(ratio))
        .unwrap_or(4.0) as f32
}

/// ogkalu RT-DETR-v2 可选检测适配器（classes: 0=bubble, 1=text_bubble, 2=text_free）
pub struct RtDetrDetector {
    session: Mutex<Session>,
    input_size: u32,
    tiling_ratio: f32,
    tile_overlap: u32,
    conf_threshold: f32,
}

impl RtDetrDetector {
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let weights = resolve_plugin_file(info, "weights", ".onnx", "detector.onnx");
        if !weights.is_file() {
            return Err(AppError::NotFound(format!(
                "未找到 RT-DETR-v2 权重: {}",
                weights.display()
            )));
        }
        let inp = info.input.as_ref();
        let def = info.defaults.as_ref();
        let input_size = resolve_input_size(inp);
        let overlap = inp
            .and_then(|v| v.get("tile_overlap"))
            .and_then(|v| v.as_u64())
            .unwrap_or(128) as u32;
        let conf = def
            .and_then(|v| v.get("conf_threshold"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.35) as f32;

        let session = build_ort_session(&weights, 2_000_000_000)?;
        Ok(Self {
            session: Mutex::new(session),
            input_size,
            tiling_ratio: resolve_tiling_ratio(inp),
            tile_overlap: clamp_tile_overlap(Some(overlap as u64), input_size),
            conf_threshold: conf.clamp(0.1, 0.9),
        })
    }

    fn infer_tile(
        &self,
        tile_rgb: &RgbImage,
        tile_y_offset: f32,
        tile_y_scale: f32,
    ) -> AppResult<Vec<RawCandidate>> {
        let (tw, th) = tile_rgb.dimensions();
        let tensor = build_input_tensor(tile_rgb, self.input_size);

        let orig_sizes = Array2::from_shape_vec((1, 2), vec![tw as i64, th as i64])
            .map_err(|e| AppError::Validation(e.to_string()))?;

        let img_in = TensorRef::from_array_view(tensor.view())
            .map_err(|e| AppError::Validation(format!("构建 RT-DETR 输入张量失败: {e}")))?;
        let sz_in = TensorRef::from_array_view(orig_sizes.view())
            .map_err(|e| AppError::Validation(format!("构建 RT-DETR 尺寸张量失败: {e}")))?;

        let mut session = self
            .session
            .lock()
            .map_err(|_| AppError::Channel("RT-DETR Session 锁异常".to_string()))?;
        let outputs = session
            .run(ort::inputs![img_in, sz_in])
            .map_err(|e| AppError::Validation(format!("RT-DETR 推理失败: {e}")))?;

        if outputs.len() < 3 {
            return Err(AppError::Validation(format!("RT-DETR 输出数量不足: 期望 3 个，实际 {}", outputs.len())));
        }
        let labels = outputs[0]
            .try_extract_array::<i64>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR labels 失败: {e}")))?;
        let boxes = outputs[1]
            .try_extract_array::<f32>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR boxes 失败: {e}")))?;
        let scores = outputs[2]
            .try_extract_array::<f32>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR scores 失败: {e}")))?;

        let num_q = check_rtdetr_output_shapes(labels.shape(), scores.shape(), boxes.shape())?;
        let mut out = Vec::new();
        for q in 0..num_q {
            let cls = labels[[0, q]];
            let score = scores[[0, q]];
            // 只保留 text_bubble(1) 与 text_free(2)，跳过 bubble(0)
            if (cls != 1 && cls != 2) || score < self.conf_threshold {
                continue;
            }
            let x1 = (boxes[[0, q, 0]] / tw.max(1) as f32).clamp(0.0, 1.0);
            let y1 = (boxes[[0, q, 1]] / th.max(1) as f32).clamp(0.0, 1.0);
            let x2 = (boxes[[0, q, 2]] / tw.max(1) as f32).clamp(0.0, 1.0);
            let y2 = (boxes[[0, q, 3]] / th.max(1) as f32).clamp(0.0, 1.0);
            let lw = (x2 - x1).max(0.0);
            let lh = (y2 - y1).max(0.0);
            if lw < 0.003 || lh < 0.003 {
                continue;
            }
            let page_y = (tile_y_offset + y1 * tile_y_scale).clamp(0.0, 1.0);
            let page_h = (lh * tile_y_scale).clamp(0.0, 1.0 - page_y);
            out.push(RawCandidate {
                class_id: cls as usize,
                confidence: score,
                bbox: [x1, page_y, lw, page_h],
                local_bbox: [x1, y1, lw, lh],
                tile_y_offset,
                tile_y_scale,
                mask_288: None,
            });
        }
        Ok(out)
    }
}

/// 把一块 RGB 图像变成模型输入张量：缩放到 `size × size`，取值 0..1。该模型的预处理器不做归一化
/// （`preprocessor_config.json` 里 `do_normalize=false`、`rescale_factor=1/255`），形状 `(1, 3, size, size)`。
/// 对拍导出工具用同一个函数导出输入张量，保证比对的正是推理时送进模型的数值
pub fn build_input_tensor(tile_rgb: &RgbImage, size: u32) -> Array4<f32> {
    let sz = size as usize;
    let resized_f32 = crate::ai::resize_util::resize_rgb_bilinear_aa_f32(tile_rgb, size, size);
    let mut tensor = Array4::<f32>::zeros((1, 3, sz, sz));
    for y in 0..sz {
        for x in 0..sz {
            let off = (y * sz + x) * 3;
            for c in 0..3 {
                tensor[[0, c, y, x]] = resized_f32[off + c];
            }
        }
    }
    tensor
}

/// 将 RT-DETR 类别映射为统一区域语义（text_bubble -> in_bubble=true, text_free -> in_bubble=false）
pub fn map_rtdetr_class_flags(class_id: usize) -> (bool, bool) {
    match class_id {
        1 => (true, false),
        _ => (false, false),
    }
}

impl DetectorEngine for RtDetrDetector {
    fn detect(&self, rgb: &ImageBuffer, lang: &str) -> AppResult<Vec<DetectedRegion>> {
        let full_img = RgbImage::from_raw(rgb.width, rgb.height, rgb.rgb.clone())
            .ok_or_else(|| AppError::Validation("图像缓冲区尺寸不匹配".to_string()))?;

        let raw_all = if (rgb.height as f32 / rgb.width.max(1) as f32) > self.tiling_ratio {
            let mut merged = Vec::new();
            for (y, h) in compute_vertical_tiles(rgb.height, self.input_size.max(256), self.tile_overlap) {
                let crop = image::imageops::crop_imm(&full_img, 0, y, rgb.width, h).to_image();
                let y_off = y as f32 / rgb.height.max(1) as f32;
                let y_scale = h as f32 / rgb.height.max(1) as f32;
                merged.extend(self.infer_tile(&crop, y_off, y_scale)?);
            }
            nms_candidates(merged, 0.45)
        } else {
            nms_candidates(self.infer_tile(&full_img, 0.0, 1.0)?, 0.55)
        };

        let mut regions: Vec<DetectedRegion> = raw_all
            .into_iter()
            .map(|item| {
                let (in_bubble, is_sfx) = map_rtdetr_class_flags(item.class_id);
                DetectedRegion {
                    bbox: item.bbox,
                    polygon: None,
                    mask_rle: None,
                    panel_index: None,
                    in_bubble,
                    is_sfx,
                    confidence: item.confidence,
                }
            })
            .collect();

        sort_regions_reading_order(&mut regions, !matches!(lang, "ko" | "en"));
        Ok(regions)
    }
}
