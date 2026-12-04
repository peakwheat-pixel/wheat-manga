use rustfft::{num_complex::Complex, FftPlanner};

/// 2D 正交实信号 RFFT（对齐 PyTorch `torch.fft.rfft2(..., norm='ortho')`）
pub fn rfft2_ortho_plane(plane: &[f32], h: usize, w: usize) -> Vec<Complex<f32>> {
    let mut planner = FftPlanner::<f32>::new();
    rfft2_ortho_plane_with(&mut planner, plane, h, w)
}

pub(crate) fn rfft2_ortho_plane_with(
    planner: &mut FftPlanner<f32>,
    plane: &[f32],
    h: usize,
    w: usize,
) -> Vec<Complex<f32>> {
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

pub(crate) fn irfft2_ortho_plane_with(
    planner: &mut FftPlanner<f32>,
    half_spec: &[Complex<f32>],
    h: usize,
    w: usize,
) -> Vec<f32> {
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
