//! O(N) 可分离 Felzenszwalb 2D 欧氏距离变换与自适应膨胀形态学算子

/// 根据图像短边计算自适应擦除膨胀像素数（兼顾条漫防爆与单测小图兼容性）
pub fn adaptive_inpaint_dilate_px(width: u32, height: u32, offset: i32) -> u32 {
    let short = width.min(height) as f32;
    let base = (short * 0.011).round() as i32;
    let clamped_base = if short >= 400.0 {
        base.clamp(8, 22)
    } else {
        base.clamp(3, 20)
    };
    let min_dil = if short >= 400.0 { 4 } else { 2 };
    (clamped_base + offset).clamp(min_dil, 30) as u32
}

/// 使用圆形结构元进行 O(W*H) 精确欧氏膨胀（半径 radius_px）
pub fn dilate_disk_mask(src: &[u8], w: usize, h: usize, radius_px: u32) -> Vec<u8> {
    if radius_px == 0 || w == 0 || h == 0 || src.len() != w * h {
        return src.to_vec();
    }
    let r_sq = (radius_px as f64) * (radius_px as f64) + 1e-6;
    let dist_sq = edt_2d_sq(src, w, h, true);
    dist_sq
        .into_iter()
        .map(|d| if d <= r_sq { 255 } else { 0 })
        .collect()
}

/// 使用圆形结构元进行 O(W*H) 精确欧氏腐蚀（半径 radius_px，对偶于背景距离变换）
pub fn erode_disk_mask(src: &[u8], w: usize, h: usize, radius_px: u32) -> Vec<u8> {
    if radius_px == 0 || w == 0 || h == 0 || src.len() != w * h {
        return src.to_vec();
    }
    let r_sq = (radius_px as f64) * (radius_px as f64) + 1e-6;
    let dist_sq = edt_2d_sq(src, w, h, false);
    dist_sq
        .into_iter()
        .map(|d| if d > r_sq { 255 } else { 0 })
        .collect()
}

/// 闭运算（先膨胀再腐蚀）：用于填平气泡掩膜内部折角锯齿与小孔洞
pub fn close_disk_mask(src: &[u8], w: usize, h: usize, radius_px: u32) -> Vec<u8> {
    if radius_px == 0 || w == 0 || h == 0 || src.len() != w * h {
        return src.to_vec();
    }
    let dilated = dilate_disk_mask(src, w, h, radius_px);
    erode_disk_mask(&dilated, w, h, radius_px)
}

const EDT_INF: f64 = 1e12;

/// 计算二值掩膜到目标集合（target_fg=true 为前景，false 为背景）的精确平方欧氏距离
fn edt_2d_sq(src: &[u8], w: usize, h: usize, target_fg: bool) -> Vec<f64> {
    let mut grid = vec![0.0_f64; w * h];
    let max_dim = w.max(h);
    let mut f_buf = vec![0.0_f64; max_dim];
    let mut d_buf = vec![0.0_f64; max_dim];
    let mut v_buf = vec![0_usize; max_dim];
    let mut z_buf = vec![0.0_f64; max_dim + 1];

    // 纵向 1D 距离变换
    for x in 0..w {
        for y in 0..h {
            let is_fg = src[y * w + x] > 0;
            f_buf[y] = if is_fg == target_fg { 0.0 } else { EDT_INF };
        }
        dt_1d(&f_buf[..h], &mut d_buf[..h], &mut v_buf, &mut z_buf);
        for y in 0..h {
            grid[y * w + x] = d_buf[y];
        }
    }

    // 横向 1D 距离变换
    for y in 0..h {
        let row = &grid[y * w..(y + 1) * w];
        f_buf[..w].copy_from_slice(row);
        dt_1d(&f_buf[..w], &mut d_buf[..w], &mut v_buf, &mut z_buf);
        grid[y * w..(y + 1) * w].copy_from_slice(&d_buf[..w]);
    }
    grid
}

/// Felzenszwalb & Huttenlocher 1D 抛物线下包络线性算法
fn dt_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k: usize = 0;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;

    for q in 1..n {
        let fq = f[q] + (q as f64) * (q as f64);
        let mut s;
        loop {
            let r = v[k];
            let fr = f[r] + (r as f64) * (r as f64);
            s = (fq - fr) / (2.0 * (q as f64 - r as f64));
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                break;
            }
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }

    k = 0;
    for q in 0..n {
        while z[k + 1] < (q as f64) {
            k += 1;
        }
        let dx = (q as f64) - (v[k] as f64);
        d[q] = dx * dx + f[v[k]];
    }
}
