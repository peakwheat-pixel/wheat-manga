use std::path::Path;
use std::sync::Mutex;

use image::RgbImage;
use ndarray::Array4;
use ort::session::Session;
use ort::value::TensorRef;

use crate::ai::detector_post::{
    compute_vertical_tiles, mask_to_polygon_sized, mask_to_rle_sized, nms_candidates,
    overlap_ratio_in_bubble, sigmoid, sort_regions_reading_order, RawCandidate,
};
use crate::ai::ort_util::build_ort_session;
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer};
use crate::error::{AppError, AppResult};

const DEFAULT_INPUT_SIZE: u32 = 1152;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];
// 与 MODEL_PLUGIN_SPEC.md 及 PyTorch 参考生成器对齐：text=0.35, onomatopoeia=0.20, bubble=0.50, panel=0.50
const DEFAULT_THRESHOLDS: [f32; 4] = [0.35, 0.20, 0.50, 0.50];

pub struct RfDetrDetector {
    session: Mutex<Session>,
    input_size: u32,
    tiling_ratio: f32,
    tile_overlap: u32,
    thresholds: [f32; 4],
    bubble_contain_ratio: f32,
}

impl RfDetrDetector {
    /// 按 model.json 动态加载检测模型及其输入/阈值参数
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let weights_path = resolve_plugin_file(info, "weights", ".onnx", "rfdetr-seg-2xlarge.onnx");
        let inp = info.input.as_ref();
        let def = info.defaults.as_ref();
        let size = (inp.and_then(|v| v.get("size")).and_then(|v| v.as_u64()).unwrap_or(DEFAULT_INPUT_SIZE as u64) as u32).clamp(256, 2048);
        let ratio = inp.and_then(|v| v.get("dynamic_tiling_ratio")).and_then(|v| v.as_f64()).unwrap_or(4.0) as f32;
        let overlap = (inp.and_then(|v| v.get("tile_overlap")).and_then(|v| v.as_u64()).unwrap_or(128) as u32).min(size / 2);
        let mut thresholds = DEFAULT_THRESHOLDS;
        if let Some(conf) = def.and_then(|v| v.get("conf_threshold")).and_then(|v| v.as_f64()) {
            thresholds[0] = (conf as f32).clamp(0.15, 0.85);
        }
        let bubble_ratio = def.and_then(|v| v.get("bubble_contain_ratio")).and_then(|v| v.as_f64()).unwrap_or(0.80) as f32;
        Self::load_with_cfg(&weights_path, size, ratio.clamp(1.5, 20.0), overlap, thresholds, bubble_ratio.clamp(0.3, 0.98))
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
        // 注：RF-DETR 2XL 单层 Softmax/Einsum 需 7.2GB BFCArena 防碎片上限，由 EngineHub 分时互斥释放不常驻
        let session = build_ort_session(onnx_path, 7_200_000_000)?;
        Ok(Self {
            session: Mutex::new(session),
            input_size,
            tiling_ratio,
            tile_overlap,
            thresholds,
            bubble_contain_ratio,
        })
    }

    fn infer_tile(&self, tile_rgb: &RgbImage, tile_y_offset: f32, tile_y_scale: f32) -> AppResult<(usize, usize, Vec<RawCandidate>)> {
        let sz = self.input_size as usize;
        let resized_f32 = crate::ai::resize_util::resize_rgb_bilinear_aa_f32(tile_rgb, self.input_size, self.input_size);
        let mut tensor = Array4::<f32>::zeros((1, 3, sz, sz));
        for y in 0..sz {
            for x in 0..sz {
                let off = (y * sz + x) * 3;
                for c in 0..3 {
                    tensor[[0, c, y, x]] = (resized_f32[off + c] - MEAN[c]) / STD[c];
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

        let extract_f32 = |name: &str, idx: usize| {
            let val = outputs
                .get(name)
                .or_else(|| (idx < outputs.len()).then(|| &outputs[idx]))
                .ok_or_else(|| AppError::Validation(format!("RF-DETR 缺少输出 `{name}` (#{idx})")))?;
            val.try_extract_array::<f32>()
                .map_err(|e| AppError::Validation(format!("提取 {name} 失败: {e}")))
        };
        let dets = extract_f32("dets", 0)?;
        let labels = extract_f32("labels", 1)?;
        let masks = extract_f32("masks", 2)?;
        let mask_h = masks.shape().get(2).copied().unwrap_or(288).max(1);
        let mask_w = masks.shape().get(3).copied().unwrap_or(288).max(1);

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
            let x1 = (cx + w * 0.5).clamp(0.0, 1.0);
            let y1 = (cy + h * 0.5).clamp(0.0, 1.0);
            if x1 <= x || y1 <= y { continue; }
            let local_bbox = [x, y, x1 - x, y1 - y];
            let page_y = (tile_y_offset + local_bbox[1] * tile_y_scale).clamp(0.0, 1.0);
            let page_h = (local_bbox[3] * tile_y_scale).clamp(0.0, 1.0 - page_y);
            let page_bbox = [local_bbox[0], page_y, local_bbox[2], page_h];

            let mask_slice = if cls_id <= 1 {
                let mut m = Vec::with_capacity(mask_h * mask_w);
                for my in 0..mask_h {
                    for mx in 0..mask_w {
                        m.push(masks[[0, q, my, mx]]);
                    }
                }
                Some((mask_w, mask_h, m))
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
                mask_288: mask_slice.map(|(_, _, v)| v),
            });
        }
        let _ = (mask_w, mask_h);
        Ok((mask_w, mask_h, out))
    }
}

impl DetectorEngine for RfDetrDetector {
    fn detect(&self, rgb: &ImageBuffer, lang: &str) -> AppResult<Vec<DetectedRegion>> {
        let full_img = RgbImage::from_raw(rgb.width, rgb.height, rgb.rgb.clone())
            .ok_or_else(|| AppError::Validation("图像缓冲区尺寸不匹配".to_string()))?;

        let (mut mask_w, mut mask_h) = (288usize, 288usize);
        let raw_all = if (rgb.height as f32 / rgb.width.max(1) as f32) > self.tiling_ratio {
            let mut merged = Vec::new();
            for (y, h) in compute_vertical_tiles(rgb.height, self.input_size.max(256), self.tile_overlap) {
                let crop = image::imageops::crop_imm(&full_img, 0, y, rgb.width, h).to_image();
                let y_off = y as f32 / rgb.height.max(1) as f32;
                let y_scale = h as f32 / rgb.height.max(1) as f32;
                let (mw, mh, cands) = self.infer_tile(&crop, y_off, y_scale)?;
                mask_w = mw;
                mask_h = mh;
                merged.extend(cands);
            }
            nms_candidates(merged, 0.45)
        } else {
            let (mw, mh, cands) = self.infer_tile(&full_img, 0.0, 1.0)?;
            mask_w = mw;
            mask_h = mh;
            nms_candidates(cands, 0.55)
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
                .and_then(|m| mask_to_polygon_sized(m, mask_w, mask_h, &item.local_bbox, item.tile_y_offset, item.tile_y_scale));
            let mask_rle = item
                .mask_288
                .as_deref()
                .and_then(|m| mask_to_rle_sized(m, mask_w, mask_h, &item.local_bbox, item.tile_y_offset, item.tile_y_scale));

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
