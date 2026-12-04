use std::path::Path;
use std::sync::Mutex;

use image::{imageops::FilterType, RgbImage};
use ndarray::Array4;
use ort::session::Session;
use ort::value::TensorRef;

use crate::ai::detector_post::{
    mask_to_polygon, mask_to_rle, nms_candidates, overlap_ratio_in_bubble, sigmoid,
    sort_regions_reading_order, RawCandidate,
};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::error::{AppError, AppResult};

const DEFAULT_INPUT_SIZE: u32 = 1152;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];
// 与 onnx_config.json 对齐：text=0.25, onomatopoeia=0.20, bubble=0.50, panel=0.50
const DEFAULT_THRESHOLDS: [f32; 4] = [0.25, 0.20, 0.50, 0.50];

pub struct RfDetrDetector {
    session: Mutex<Session>,
    input_size: u32,
    tiling_ratio: f32,
    tile_overlap: u32,
    thresholds: [f32; 4],
    bubble_contain_ratio: f32,
}

impl RfDetrDetector {
    pub fn load(model_dir: &Path) -> AppResult<Self> {
        let onnx_path = model_dir.join("rfdetr-seg-2xlarge.onnx");
        Self::load_with_cfg(&onnx_path, DEFAULT_INPUT_SIZE, 4.0, 128, DEFAULT_THRESHOLDS, 0.80)
    }

    /// 按 model.json 动态加载检测模型及其输入/阈值参数
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let weights_path = resolve_plugin_file(info, "weights", ".onnx", "rfdetr-seg-2xlarge.onnx");
        let inp = info.input.as_ref();
        let def = info.defaults.as_ref();
        let size = inp.and_then(|v| v.get("size")).and_then(|v| v.as_u64()).unwrap_or(DEFAULT_INPUT_SIZE as u64) as u32;
        let ratio = inp.and_then(|v| v.get("dynamic_tiling_ratio")).and_then(|v| v.as_f64()).unwrap_or(4.0) as f32;
        let overlap = inp.and_then(|v| v.get("tile_overlap")).and_then(|v| v.as_u64()).unwrap_or(128) as u32;
        let mut thresholds = DEFAULT_THRESHOLDS;
        if let Some(conf) = def.and_then(|v| v.get("conf_threshold")).and_then(|v| v.as_f64()) {
            thresholds[0] = (conf as f32).clamp(0.15, 0.85);
        }
        let bubble_ratio = def.and_then(|v| v.get("bubble_contain_ratio")).and_then(|v| v.as_f64()).unwrap_or(0.80) as f32;
        Self::load_with_cfg(&weights_path, size.max(256), ratio.max(1.5), overlap, thresholds, bubble_ratio.clamp(0.3, 0.98))
    }

    fn load_with_cfg(
        onnx_path: &Path,
        input_size: u32,
        tiling_ratio: f32,
        tile_overlap: u32,
        thresholds: [f32; 4],
        bubble_contain_ratio: f32,
    ) -> AppResult<Self> {
        if !onnx_path.is_file() {
            return Err(AppError::NotFound(format!("未找到检测模型权重: {}", onnx_path.display())));
        }
        // 注：RF-DETR 2XL 单层 Softmax workspace 实测峰值约 2.04GB，配额设 6.2GB 以防 BFCArena OOM，并在 OCR 前释放
        let session = build_ort_session(onnx_path, 6_200_000_000)?;
        Ok(Self {
            session: Mutex::new(session),
            input_size,
            tiling_ratio,
            tile_overlap,
            thresholds,
            bubble_contain_ratio,
        })
    }

    fn infer_tile(&self, tile_rgb: &RgbImage, tile_y_offset: f32, tile_y_scale: f32) -> AppResult<Vec<RawCandidate>> {
        let sz = self.input_size as usize;
        let resized = image::imageops::resize(tile_rgb, self.input_size, self.input_size, FilterType::Triangle);
        let mut tensor = Array4::<f32>::zeros((1, 3, sz, sz));
        for y in 0..sz {
            for x in 0..sz {
                let p = resized.get_pixel(x as u32, y as u32).0;
                for c in 0..3 {
                    tensor[[0, c, y, x]] = (p[c] as f32 / 255.0 - MEAN[c]) / STD[c];
                }
            }
        }

        let input_val = TensorRef::from_array_view(tensor.view())
            .map_err(|e| AppError::Validation(format!("构建检测输入张量失败: {e}")))?;

        let mut session = self
            .session
            .lock()
            .map_err(|_| AppError::Channel("检测 Session 锁异常".to_string()))?;
        let outputs = session
            .run(ort::inputs![input_val])
            .map_err(|e| AppError::Validation(format!("检测推理失败: {e}")))?;

        let dets = outputs[0].try_extract_array::<f32>().map_err(|e| AppError::Validation(format!("提取 dets 失败: {e}")))?;
        let labels = outputs[1].try_extract_array::<f32>().map_err(|e| AppError::Validation(format!("提取 labels 失败: {e}")))?;
        let masks = outputs[2].try_extract_array::<f32>().map_err(|e| AppError::Validation(format!("提取 masks 失败: {e}")))?;

        let num_queries = dets.shape().get(1).copied().unwrap_or(300);
        let mut out = Vec::new();
        for q in 0..num_queries {
            let mut best_cls = None;
            let mut best_score = 0.0_f32;
            for c in 0..4 {
                let score = sigmoid(labels[[0, q, c]]);
                if score >= self.thresholds[c] && score > best_score {
                    best_score = score;
                    best_cls = Some(c);
                }
            }
            let Some(cls_id) = best_cls else { continue };
            let cx = dets[[0, q, 0]];
            let cy = dets[[0, q, 1]];
            let w = dets[[0, q, 2]].max(0.0);
            let h = dets[[0, q, 3]].max(0.0);
            let x = (cx - w * 0.5).clamp(0.0, 1.0);
            let y = (cy - h * 0.5).clamp(0.0, 1.0);
            let local_bbox = [x, y, w.min(1.0 - x), h.min(1.0 - y)];
            let page_y = (tile_y_offset + local_bbox[1] * tile_y_scale).clamp(0.0, 1.0);
            let page_h = (local_bbox[3] * tile_y_scale).clamp(0.0, 1.0 - page_y);
            let page_bbox = [local_bbox[0], page_y, local_bbox[2], page_h];

            let mask_slice = if cls_id <= 1 {
                let mut m = Vec::with_capacity(288 * 288);
                for my in 0..288 {
                    for mx in 0..288 {
                        m.push(masks[[0, q, my, mx]]);
                    }
                }
                Some(m)
            } else {
                None
            };

            out.push(RawCandidate {
                class_id: cls_id,
                confidence: best_score,
                bbox: page_bbox,
                local_bbox,
                tile_y_offset,
                tile_y_scale,
                mask_288: mask_slice,
            });
        }
        Ok(out)
    }
}

impl DetectorEngine for RfDetrDetector {
    fn detect(&self, rgb: &ImageBuffer, lang: &str) -> AppResult<Vec<DetectedRegion>> {
        let full_img = RgbImage::from_raw(rgb.width, rgb.height, rgb.rgb.clone())
            .ok_or_else(|| AppError::Validation("图像缓冲区尺寸不匹配".to_string()))?;

        let raw_all = if (rgb.height as f32 / rgb.width.max(1) as f32) > self.tiling_ratio {
            let mut merged = Vec::new();
            // 严格按 1152px 切片与 128px 重叠步长滑动，避免窄宽长图漏扫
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

        let rtl = lang != "ko";
        let bubbles: Vec<RawCandidate> = raw_all.iter().filter(|r| r.class_id == 2).cloned().collect();
        let mut panels: Vec<RawCandidate> = raw_all.iter().filter(|r| r.class_id == 3).cloned().collect();
        panels.sort_by(|a, b| {
            (a.bbox[1] * 8.0).round().total_cmp(&(b.bbox[1] * 8.0).round()).then_with(|| {
                if rtl { b.bbox[0].total_cmp(&a.bbox[0]) } else { a.bbox[0].total_cmp(&b.bbox[0]) }
            })
        });

        let mut regions = Vec::new();
        for item in raw_all.into_iter().filter(|r| r.class_id <= 1) {
            let is_sfx = item.class_id == 1;
            let in_bubble = !is_sfx && overlap_ratio_in_bubble(&item.bbox, &bubbles, self.bubble_contain_ratio);
            let cx = item.bbox[0] + item.bbox[2] * 0.5;
            let cy = item.bbox[1] + item.bbox[3] * 0.5;
            let panel_index = panels
                .iter()
                .position(|p| cx >= p.bbox[0] && cx <= p.bbox[0] + p.bbox[2] && cy >= p.bbox[1] && cy <= p.bbox[1] + p.bbox[3])
                .map(|idx| idx as u32);

            let polygon = item
                .mask_288
                .as_deref()
                .and_then(|m| mask_to_polygon(m, &item.local_bbox, item.tile_y_offset, item.tile_y_scale));
            let mask_rle = item
                .mask_288
                .as_deref()
                .and_then(|m| mask_to_rle(m, &item.local_bbox, item.tile_y_offset, item.tile_y_scale));

            regions.push(DetectedRegion {
                bbox: item.bbox,
                polygon,
                mask_rle,
                panel_index,
                in_bubble,
                is_sfx,
                confidence: item.confidence,
            });
        }

        sort_regions_reading_order(&mut regions, rtl);
        Ok(regions)
    }
}
