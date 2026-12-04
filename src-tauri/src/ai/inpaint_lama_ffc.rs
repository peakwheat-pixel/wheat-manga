use candle_core::{Device, Module, ModuleT, Tensor};
use candle_nn::{
    batch_norm, conv2d_no_bias, ops, BatchNorm, BatchNormConfig, Conv2d, Conv2dConfig, VarBuilder,
};
use rustfft::{num_complex::Complex, FftPlanner};

use crate::ai::inpaint_lama::reflection_pad2d;
use crate::error::{AppError, AppResult};

fn candle_err(e: candle_core::Error) -> AppError {
    AppError::Validation(format!("Candle LaMa 推理异常: {e}"))
}

fn load_bn(vb: VarBuilder, channels: usize) -> AppResult<BatchNorm> {
    batch_norm(channels, BatchNormConfig::default(), vb).map_err(candle_err)
}

fn conv_nb(
    vb: VarBuilder,
    in_c: usize,
    out_c: usize,
    k: usize,
    cfg: Conv2dConfig,
) -> AppResult<Conv2d> {
    conv2d_no_bias(in_c, out_c, k, cfg, vb).map_err(candle_err)
}

pub struct FourierUnit {
    conv_layer: Conv2d,
    bn: BatchNorm,
}

impl FourierUnit {
    pub fn load(vb: VarBuilder, in_c: usize, out_c: usize) -> AppResult<Self> {
        let cfg = Conv2dConfig::default();
        let conv_layer = conv_nb(vb.pp("conv_layer"), in_c * 2, out_c * 2, 1, cfg)?;
        let bn = load_bn(vb.pp("bn"), out_c * 2)?;
        Ok(Self { conv_layer, bn })
    }

    pub fn forward(&self, x: &Tensor) -> AppResult<Tensor> {
        let (b, c, h, w) = x.dims4().map_err(candle_err)?;
        let half_w = w / 2 + 1;
        let dev = x.device().clone();
        let data = x.to_device(&Device::Cpu).map_err(candle_err)?.flatten_all().map_err(candle_err)?.to_vec1::<f32>().map_err(candle_err)?;

        let mut freq_flat = vec![0.0_f32; b * c * 2 * h * half_w];
        let mut planner = FftPlanner::<f32>::new();
        for bi in 0..b {
            for ci in 0..c {
                let src_plane = (bi * c + ci) * h * w;
                let half_spec = rfft2_ortho_plane_with(&mut planner, &data[src_plane..src_plane + h * w], h, w);
                let re_base = (bi * (c * 2) + ci * 2) * h * half_w;
                let im_base = (bi * (c * 2) + ci * 2 + 1) * h * half_w;
                for (i, v) in half_spec.iter().enumerate() {
                    freq_flat[re_base + i] = v.re;
                    freq_flat[im_base + i] = v.im;
                }
            }
        }

        let f_tensor = Tensor::from_vec(freq_flat, (b, c * 2, h, half_w), &dev).map_err(candle_err)?;
        let y = self.bn.forward_t(&self.conv_layer.forward(&f_tensor).map_err(candle_err)?, false).map_err(candle_err)?.relu().map_err(candle_err)?;
        let out_c = y.dim(1).map_err(candle_err)? / 2;
        let y_flat = y.to_device(&Device::Cpu).map_err(candle_err)?.flatten_all().map_err(candle_err)?.to_vec1::<f32>().map_err(candle_err)?;

        let mut out_flat = vec![0.0_f32; b * out_c * h * w];
        let mut half_spec = vec![Complex::new(0.0_f32, 0.0_f32); h * half_w];
        for bi in 0..b {
            for ci in 0..out_c {
                let re_base = (bi * (out_c * 2) + ci * 2) * h * half_w;
                let im_base = (bi * (out_c * 2) + ci * 2 + 1) * h * half_w;
                for i in 0..(h * half_w) {
                    half_spec[i] = Complex::new(y_flat[re_base + i], y_flat[im_base + i]);
                }
                let plane_out = irfft2_ortho_plane_with(&mut planner, &half_spec, h, w);
                let dst_base = (bi * out_c + ci) * h * w;
                out_flat[dst_base..dst_base + h * w].copy_from_slice(&plane_out);
            }
        }

        Tensor::from_vec(out_flat, (b, out_c, h, w), &dev).map_err(candle_err)
    }
}

/// 2D 正交实信号 RFFT（对齐 PyTorch `torch.fft.rfft2(..., norm='ortho')`）
pub fn rfft2_ortho_plane(plane: &[f32], h: usize, w: usize) -> Vec<Complex<f32>> {
    let mut planner = FftPlanner::<f32>::new();
    rfft2_ortho_plane_with(&mut planner, plane, h, w)
}

fn rfft2_ortho_plane_with(planner: &mut FftPlanner<f32>, plane: &[f32], h: usize, w: usize) -> Vec<Complex<f32>> {
    let half_w = w / 2 + 1;
    let norm = 1.0_f32 / ((h * w) as f32).sqrt();
    let fft_w = planner.plan_fft_forward(w);
    let fft_h = planner.plan_fft_forward(h);
    let mut grid = vec![Complex::new(0.0_f32, 0.0_f32); h * w];
    let mut row_buf = vec![Complex::new(0.0_f32, 0.0_f32); w];
    let mut col_buf = vec![Complex::new(0.0_f32, 0.0_f32); h];
    let mut half_spec = vec![Complex::new(0.0_f32, 0.0_f32); h * half_w];

    for yi in 0..h {
        for xi in 0..w {
            row_buf[xi] = Complex::new(plane[yi * w + xi], 0.0);
        }
        fft_w.process(&mut row_buf);
        grid[yi * w..(yi + 1) * w].copy_from_slice(&row_buf);
    }
    for xi in 0..half_w {
        for yi in 0..h {
            col_buf[yi] = grid[yi * w + xi];
        }
        fft_h.process(&mut col_buf);
        for yi in 0..h {
            half_spec[yi * half_w + xi] = col_buf[yi] * norm;
        }
    }
    half_spec
}

/// 2D 正交实信号 IRFFT（先对左半频谱按列做 ifft_h 回到混合域 (y, kx)，再用 sym_y = yi 共轭补全右半频谱）
pub fn irfft2_ortho_plane(half_spec: &[Complex<f32>], h: usize, w: usize) -> Vec<f32> {
    let mut planner = FftPlanner::<f32>::new();
    irfft2_ortho_plane_with(&mut planner, half_spec, h, w)
}

fn irfft2_ortho_plane_with(planner: &mut FftPlanner<f32>, half_spec: &[Complex<f32>], h: usize, w: usize) -> Vec<f32> {
    let half_w = w / 2 + 1;
    let norm = 1.0_f32 / ((h * w) as f32).sqrt();
    let ifft_h = planner.plan_fft_inverse(h);
    let ifft_w = planner.plan_fft_inverse(w);
    let mut spec = vec![Complex::new(0.0_f32, 0.0_f32); h * w];
    let mut row_buf = vec![Complex::new(0.0_f32, 0.0_f32); w];
    let mut col_buf = vec![Complex::new(0.0_f32, 0.0_f32); h];
    let mut out = vec![0.0_f32; h * w];

    for xi in 0..half_w {
        for yi in 0..h {
            col_buf[yi] = half_spec[yi * half_w + xi];
        }
        ifft_h.process(&mut col_buf);
        for yi in 0..h {
            spec[yi * w + xi] = col_buf[yi];
        }
    }
    // 混合域 (y, kx) 上每行已回到实信号的 1D 水平频谱，右半共轭对称行索引为同一行 sym_y = yi
    for yi in 0..h {
        for xi in half_w..w {
            spec[yi * w + xi] = spec[yi * w + (w - xi)].conj();
        }
        row_buf.copy_from_slice(&spec[yi * w..(yi + 1) * w]);
        ifft_w.process(&mut row_buf);
        for xi in 0..w {
            out[yi * w + xi] = row_buf[xi].re * norm;
        }
    }
    out
}

pub struct SpectralTransform {
    conv1_0: Conv2d,
    conv1_1: BatchNorm,
    fu: FourierUnit,
    conv2: Conv2d,
}

impl SpectralTransform {
    pub fn load(vb: VarBuilder, in_c: usize, out_c: usize) -> AppResult<Self> {
        let mid_c = out_c / 2;
        let cfg = Conv2dConfig::default();
        Ok(Self {
            conv1_0: conv_nb(vb.pp("conv1.0"), in_c, mid_c, 1, cfg)?,
            conv1_1: load_bn(vb.pp("conv1.1"), mid_c)?,
            fu: FourierUnit::load(vb.pp("fu"), mid_c, mid_c)?,
            conv2: conv_nb(vb.pp("conv2"), mid_c, out_c, 1, cfg)?,
        })
    }

    pub fn forward(&self, x: &Tensor) -> AppResult<Tensor> {
        let x1 = self.conv1_0.forward(x).map_err(candle_err)?;
        let x1 = self.conv1_1.forward_t(&x1, false).map_err(candle_err)?;
        let x1 = x1.relu().map_err(candle_err)?;
        let fu_out = self.fu.forward(&x1)?;
        let sum = (&x1 + &fu_out).map_err(candle_err)?;
        self.conv2.forward(&sum).map_err(candle_err)
    }
}

pub struct FfcBnAct {
    convl2l: Option<Conv2d>,
    convl2g: Option<Conv2d>,
    convg2l: Option<Conv2d>,
    convg2g: Option<SpectralTransform>,
    bn_l: Option<BatchNorm>,
    bn_g: Option<BatchNorm>,
    pad: usize,
    use_act: bool,
}

impl FfcBnAct {
    pub fn load(
        vb: VarBuilder,
        in_c: usize,
        out_c: usize,
        k: usize,
        stride: usize,
        pad: usize,
        ratio_gin: f64,
        ratio_gout: f64,
        use_act: bool,
    ) -> AppResult<Self> {
        let in_cg = (in_c as f64 * ratio_gin).round() as usize;
        let in_cl = in_c - in_cg;
        let out_cg = (out_c as f64 * ratio_gout).round() as usize;
        let out_cl = out_c - out_cg;

        let ffc_vb = vb.pp("ffc");
        let cfg = Conv2dConfig { stride, padding: 0, ..Default::default() };
        let convl2l = (in_cl > 0 && out_cl > 0)
            .then(|| conv_nb(ffc_vb.pp("convl2l"), in_cl, out_cl, k, cfg))
            .transpose()?;
        let convl2g = (in_cl > 0 && out_cg > 0)
            .then(|| conv_nb(ffc_vb.pp("convl2g"), in_cl, out_cg, k, cfg))
            .transpose()?;
        let convg2l = (in_cg > 0 && out_cl > 0)
            .then(|| conv_nb(ffc_vb.pp("convg2l"), in_cg, out_cl, k, cfg))
            .transpose()?;
        let convg2g = (in_cg > 0 && out_cg > 0)
            .then(|| SpectralTransform::load(ffc_vb.pp("convg2g"), in_cg, out_cg))
            .transpose()?;

        let bn_l = (out_cl > 0).then(|| load_bn(vb.pp("bn_l"), out_cl)).transpose()?;
        let bn_g = (out_cg > 0).then(|| load_bn(vb.pp("bn_g"), out_cg)).transpose()?;

        Ok(Self {
            convl2l,
            convl2g,
            convg2l,
            convg2g,
            bn_l,
            bn_g,
            pad,
            use_act,
        })
    }

    pub fn forward(&self, x_l: Option<&Tensor>, x_g: Option<&Tensor>) -> AppResult<(Option<Tensor>, Option<Tensor>)> {
        let xl_pad = x_l.map(|t| reflection_pad2d(t, self.pad)).transpose()?;
        let xg_pad = x_g.map(|t| reflection_pad2d(t, self.pad)).transpose()?;

        let mut out_l = match (&self.convl2l, &xl_pad) {
            (Some(c), Some(x)) => Some(c.forward(x).map_err(candle_err)?),
            _ => None,
        };
        if let (Some(c), Some(xg)) = (&self.convg2l, &xg_pad) {
            let add = c.forward(xg).map_err(candle_err)?;
            out_l = Some(match out_l {
                Some(cur) => (&cur + &add).map_err(candle_err)?,
                None => add,
            });
        }

        let mut out_g = match (&self.convl2g, &xl_pad) {
            (Some(c), Some(x)) => Some(c.forward(x).map_err(candle_err)?),
            _ => None,
        };
        if let (Some(c), Some(xg)) = (&self.convg2g, x_g) {
            let add = c.forward(xg)?;
            out_g = Some(match out_g {
                Some(cur) => (&cur + &add).map_err(candle_err)?,
                None => add,
            });
        }

        if let (Some(bn), Some(t)) = (&self.bn_l, &out_l) {
            let v = bn.forward_t(t, false).map_err(candle_err)?;
            out_l = Some(if self.use_act { v.relu().map_err(candle_err)? } else { v });
        }
        if let (Some(bn), Some(t)) = (&self.bn_g, &out_g) {
            let v = bn.forward_t(t, false).map_err(candle_err)?;
            out_g = Some(if self.use_act { v.relu().map_err(candle_err)? } else { v });
        }

        Ok((out_l, out_g))
    }
}

pub fn sigmoid_tensor(t: &Tensor) -> AppResult<Tensor> {
    ops::sigmoid(t).map_err(candle_err)
}
