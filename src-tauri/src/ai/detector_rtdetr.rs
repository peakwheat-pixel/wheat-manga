use std::sync::Mutex;

use image::{imageops::FilterType, RgbImage};
use ndarray::{Array2, Array4};
use ort::session::Session;
use ort::value::TensorRef;

use crate::ai::detector_post::{
    nms_candidates, sort_regions_reading_order, RawCandidate,
};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::resolve_plugin_file;
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::ai::registry::ModelPluginInfo;
use crate::error::{AppError, AppResult};

const DEFAULT_SIZE: u32 = 640;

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
        let size = inp
            .and_then(|v| v.get("size"))
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_SIZE as u64) as u32;
        let ratio = inp
            .and_then(|v| v.get("dynamic_tiling_ratio"))
            .and_then(|v| v.as_f64())
            .unwrap_or(4.0) as f32;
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
            input_size: size.max(320),
            tiling_ratio: ratio.max(1.5),
            tile_overlap: overlap,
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
        let sz = self.input_size as usize;
        let resized = image::imageops::resize(tile_rgb, self.input_size, self.input_size, FilterType::Triangle);

        // preprocessor_config.json 明确 do_normalize=false, rescale_factor=1/255
        let mut tensor = Array4::<f32>::zeros((1, 3, sz, sz));
        for y in 0..sz {
            for x in 0..sz {
                let p = resized.get_pixel(x as u32, y as u32).0;
                for c in 0..3 {
                    tensor[[0, c, y, x]] = p[c] as f32 / 255.0;
                }
            }
        }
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

        let labels = outputs[0]
            .try_extract_array::<i64>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR labels 失败: {e}")))?;
        let boxes = outputs[1]
            .try_extract_array::<f32>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR boxes 失败: {e}")))?;
        let scores = outputs[2]
            .try_extract_array::<f32>()
            .map_err(|e| AppError::Validation(format!("提取 RT-DETR scores 失败: {e}")))?;

        let num_q = labels.shape().get(1).copied().unwrap_or(300);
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
            let tile_h = self.input_size.min(rgb.height).max(256);
            let step = tile_h.saturating_sub(self.tile_overlap).max(1);
            let mut y = 0;
            while y < rgb.height {
                let h = tile_h.min(rgb.height - y);
                let crop = image::imageops::crop_imm(&full_img, 0, y, rgb.width, h).to_image();
                let y_off = y as f32 / rgb.height.max(1) as f32;
                let y_scale = h as f32 / rgb.height.max(1) as f32;
                merged.extend(self.infer_tile(&crop, y_off, y_scale)?);
                if y + h >= rgb.height {
                    break;
                }
                y += step;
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

        sort_regions_reading_order(&mut regions, lang != "ko");
        Ok(regions)
    }
}
