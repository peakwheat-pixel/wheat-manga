use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use candle_core::{DType, Device, DeviceLocation, Module, ModuleT, Tensor};
use candle_nn::{
    batch_norm, conv2d, conv_transpose2d, BatchNorm, BatchNormConfig, Conv2d, Conv2dConfig,
    ConvTranspose2d, ConvTranspose2dConfig, VarBuilder,
};

use crate::ai::inpaint_lama_ffc::{sigmoid_tensor, FfcBnAct};
use crate::ai::registry::{resolve_plugin_file, ModelPluginInfo};
use crate::ai::traits::{ImageBuffer, InpaintEngine, MaskBuffer};
use crate::error::{AppError, AppResult};

fn reflect_index(idx: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let period = (len - 1) as isize;
    let mut i = idx;
    while i < 0 || i > period {
        i = if i < 0 { -i } else { 2 * period - i };
    }
    i as usize
}

const MAX_REFLECT_PAD_CACHE: usize = 64;
static REFLECT_PAD_CACHE: OnceLock<Mutex<HashMap<(DeviceLocation, usize, usize), Tensor>>> = OnceLock::new();

/// 释放全部缓存的 reflection_pad 索引张量（随 LaMa 槽位销毁同步清理，防止绑定旧 CUDA Context）
pub(crate) fn clear_reflect_pad_cache() {
    if let Some(map) = REFLECT_PAD_CACHE.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn get_reflect_idx(len: usize, pad: usize, dev: &Device) -> AppResult<Tensor> {
    let map = REFLECT_PAD_CACHE.get_or_init(Default::default);
    let loc = dev.location();
    let key = (loc, len, pad);
    {
        let g = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = g.get(&key) {
            if t.device().same_device(dev) {
                return Ok(t.clone());
            }
        }
    }
    let idx: Vec<u32> = (-(pad as isize)..(len + pad) as isize).map(|i| reflect_index(i, len) as u32).collect();
    let tensor = Tensor::from_vec(idx, (len + 2 * pad,), dev).map_err(ce)?;
    let mut g = map.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|k, v| k.0 != loc || v.device().same_device(dev));
    if g.len() >= MAX_REFLECT_PAD_CACHE { g.clear(); }
    g.insert(key, tensor.clone());
    Ok(tensor)
}

pub fn reflection_pad2d(x: &Tensor, pad: usize) -> AppResult<Tensor> {
    if pad == 0 { return Ok(x.clone()); }
    let (_, _, h, w) = x.dims4().map_err(ce)?;
    let dev = x.device();
    let idx_w_t = get_reflect_idx(w, pad, dev)?;
    let x_w = x.index_select(&idx_w_t, 3).map_err(ce)?;
    let idx_h_t = get_reflect_idx(h, pad, dev)?;
    x_w.index_select(&idx_h_t, 2).map_err(ce)
}

fn select_candle_device() -> Arc<Device> {
    #[cfg(feature = "cuda")]
    match Device::new_cuda(0) {
        Ok(dev) => {
            crate::ai::ort_util::record_candle_cuda_state(true, None);
            return Arc::new(dev);
        }
        Err(e) => {
            let msg = format!("Candle CUDA 初始化失败，回退 CPU: {e}");
            eprintln!("[gpu] {msg}");
            crate::ai::ort_util::record_candle_cuda_state(false, Some(msg));
        }
    }
    Arc::new(Device::Cpu)
}

fn ce(e: candle_core::Error) -> AppError {
    AppError::Validation(format!("LaMa 推理异常: {e}"))
}

struct ResnetBlock {
    conv1: FfcBnAct,
    conv2: FfcBnAct,
}

impl ResnetBlock {
    fn load(vb: VarBuilder, dim: usize) -> AppResult<Self> {
        Ok(Self {
            conv1: FfcBnAct::load(vb.pp("conv1"), dim, dim, 3, 1, 1, 0.75, 0.75, true)?,
            // 原版 saic-mdal/lama FFCResnetBlock 的 conv1 与 conv2 均启用 ReLU 激活
            conv2: FfcBnAct::load(vb.pp("conv2"), dim, dim, 3, 1, 1, 0.75, 0.75, true)?,
        })
    }

    fn forward(&self, xl: Option<&Tensor>, xg: Option<&Tensor>) -> AppResult<(Option<Tensor>, Option<Tensor>)> {
        let (h_l, h_g) = self.conv1.forward(xl, xg)?;
        let (o_l, o_g) = self.conv2.forward(h_l.as_ref(), h_g.as_ref())?;
        let next_l = match (xl, o_l) {
            (Some(a), Some(b)) => Some((a + &b).map_err(ce)?),
            (_, b) => b,
        };
        let next_g = match (xg, o_g) {
            (Some(a), Some(b)) => Some((a + &b).map_err(ce)?),
            (_, b) => b,
        };
        Ok((next_l, next_g))
    }
}

struct UpStage {
    up: ConvTranspose2d,
    bn: BatchNorm,
}

impl UpStage {
    fn load(vb_up: VarBuilder, vb_bn: VarBuilder, in_c: usize, out_c: usize) -> AppResult<Self> {
        let cfg = ConvTranspose2dConfig {
            padding: 1,
            output_padding: 1,
            stride: 2,
            ..Default::default()
        };
        let up = conv_transpose2d(in_c, out_c, 3, cfg, vb_up).map_err(ce)?;
        let bn = batch_norm(out_c, BatchNormConfig::default(), vb_bn).map_err(ce)?;
        Ok(Self { up, bn })
    }

    fn forward(&self, x: &Tensor) -> AppResult<Tensor> {
        let h = self.up.forward(x).map_err(ce)?;
        let h = self.bn.forward_t(&h, false).map_err(ce)?;
        h.relu().map_err(ce)
    }
}

/// Candle 原生动态分辨率 Big-LaMa 擦除引擎（加载 lama-manga.safetensors）
pub struct CandleLamaInpainter {
    device: Arc<Device>,
    enc1: FfcBnAct,
    enc2: FfcBnAct,
    enc3: FfcBnAct,
    enc4: FfcBnAct,
    blocks: Vec<ResnetBlock>,
    up1: UpStage,
    up2: UpStage,
    up3: UpStage,
    final_conv: Conv2d,
}

impl CandleLamaInpainter {
    /// 按插件清单 model.json 动态解析权重文件并加载 LaMa 模型
    pub fn load_from_plugin(info: &ModelPluginInfo) -> AppResult<Self> {
        let weights = resolve_plugin_file(info, "weights", ".safetensors", "lama-manga.safetensors");
        Self::load_weights(&weights)
    }

    pub fn load_weights(weights: &Path) -> AppResult<Self> {
        if !weights.is_file() {
            return Err(AppError::NotFound(format!("未找到 LaMa 权重: {}", weights.display())));
        }
        let device = select_candle_device();
        let vb = unsafe {
            VarBuilder::from_mmaped_safetensors(&[weights.to_path_buf()], DType::F32, &device)
                .map_err(ce)?
        };
        let root = vb.pp("model");

        let enc1 = FfcBnAct::load(root.pp("1"), 4, 64, 7, 1, 3, 0.0, 0.0, true)?;
        let enc2 = FfcBnAct::load(root.pp("2"), 64, 128, 3, 2, 1, 0.0, 0.0, true)?;
        let enc3 = FfcBnAct::load(root.pp("3"), 128, 256, 3, 2, 1, 0.0, 0.0, true)?;
        let enc4 = FfcBnAct::load(root.pp("4"), 256, 512, 3, 2, 1, 0.0, 0.75, true)?;

        let mut blocks = Vec::with_capacity(18);
        for idx in 5..=22 {
            blocks.push(ResnetBlock::load(root.pp(idx.to_string()), 512)?);
        }

        let up1 = UpStage::load(root.pp("24"), root.pp("25"), 512, 256)?;
        let up2 = UpStage::load(root.pp("27"), root.pp("28"), 256, 128)?;
        let up3 = UpStage::load(root.pp("30"), root.pp("31"), 128, 64)?;
        let final_conv = conv2d(64, 3, 7, Conv2dConfig::default(), root.pp("34")).map_err(ce)?;

        Ok(Self {
            device,
            enc1,
            enc2,
            enc3,
            enc4,
            blocks,
            up1,
            up2,
            up3,
            final_conv,
        })
    }

    pub fn device(&self) -> &Device {
        &self.device
    }
}

impl InpaintEngine for CandleLamaInpainter {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        crate::ai::inpaint_tiling::run_tiled_inpaint(rgb, mask, |t, m| self.inpaint_single(t, m))
    }
}

impl CandleLamaInpainter {
    fn inpaint_single(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        let w = rgb.width as usize;
        let h = rgb.height as usize;
        if w == 0 || h == 0 || rgb.width != mask.width || rgb.height != mask.height {
            return Err(AppError::Validation("擦除输入图像与掩膜尺寸不匹配".to_string()));
        }

        // Pad 到 8 的倍数以严格匹配 3 层下采样/上采样尺寸
        let pw = (w + 7) & !7;
        let ph = (h + 7) & !7;
        let mut input_vec = vec![0.0_f32; 4 * ph * pw];
        let plane = ph * pw;

        for y in 0..ph {
            let sy = y.min(h - 1);
            for x in 0..pw {
                let sx = x.min(w - 1);
                let src_rgb = (sy * w + sx) * 3;
                let m = if mask.data[sy * w + sx] > 127 { 1.0_f32 } else { 0.0_f32 };
                let keep = 1.0 - m;
                let dst = y * pw + x;
                input_vec[dst] = (rgb.rgb[src_rgb] as f32 / 255.0) * keep;
                input_vec[plane + dst] = (rgb.rgb[src_rgb + 1] as f32 / 255.0) * keep;
                input_vec[2 * plane + dst] = (rgb.rgb[src_rgb + 2] as f32 / 255.0) * keep;
                input_vec[3 * plane + dst] = m;
            }
        }

        let x = Tensor::from_vec(input_vec, (1, 4, ph, pw), &self.device).map_err(ce)?;
        let (mut xl, mut xg) = self.enc1.forward(Some(&x), None)?;
        (xl, xg) = self.enc2.forward(xl.as_ref(), xg.as_ref())?;
        (xl, xg) = self.enc3.forward(xl.as_ref(), xg.as_ref())?;
        (xl, xg) = self.enc4.forward(xl.as_ref(), xg.as_ref())?;

        for blk in &self.blocks {
            (xl, xg) = blk.forward(xl.as_ref(), xg.as_ref())?;
        }

        let cat = match (xl, xg) {
            (Some(a), Some(b)) => Tensor::cat(&[&a, &b], 1).map_err(ce)?,
            (Some(a), None) => a,
            (None, Some(b)) => b,
            _ => return Err(AppError::Validation("LaMa 特征拼接为空".to_string())),
        };

        let d1 = self.up1.forward(&cat)?;
        let d2 = self.up2.forward(&d1)?;
        let d3 = self.up3.forward(&d2)?;
        let d3_pad = reflection_pad2d(&d3, 3)?;
        let logits = self.final_conv.forward(&d3_pad).map_err(ce)?;
        let pred = sigmoid_tensor(&logits)?;

        let out_vec = pred
            .to_device(&Device::Cpu)
            .map_err(ce)?
            .flatten_all()
            .map_err(ce)?
            .to_vec1::<f32>()
            .map_err(ce)?;

        let mut final_rgb = rgb.rgb.clone();
        for y in 0..h {
            for x in 0..w {
                if mask.data[y * w + x] > 127 {
                    let dst = (y * w + x) * 3;
                    for c in 0..3 {
                        let flat_idx = (c * ph + y) * pw + x;
                        let v = (out_vec[flat_idx] * 255.0).round().clamp(0.0, 255.0) as u8;
                        final_rgb[dst + c] = v;
                    }
                }
            }
        }

        Ok(ImageBuffer {
            width: rgb.width,
            height: rgb.height,
            rgb: final_rgb,
        })
    }
}
