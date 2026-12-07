//! 实例掩膜 RLE 编码、气泡掩膜捆绑拆分及双线性上采样解码

/// 将局部 bbox 内的二值实例掩膜连同切片偏移编码为 RLE
pub fn mask_to_rle(
    mask_288: &[f32],
    local_bbox: &[f32; 4],
    tile_y_offset: f32,
    tile_y_scale: f32,
) -> Option<Vec<u8>> {
    mask_to_rle_sized(mask_288, 288, 288, local_bbox, tile_y_offset, tile_y_scale)
}

pub fn mask_to_rle_sized(
    mask: &[f32],
    mask_w: usize,
    mask_h: usize,
    local_bbox: &[f32; 4],
    tile_y_offset: f32,
    tile_y_scale: f32,
) -> Option<Vec<u8>> {
    mask_to_rle_threshold(mask, mask_w, mask_h, local_bbox, tile_y_offset, tile_y_scale, -0.5)
}

/// 按指定 logit 阈值编码局部 RLE（气泡常用 0.0，文字默认 -0.5）
pub fn mask_to_rle_threshold(
    mask: &[f32],
    mask_w: usize,
    mask_h: usize,
    local_bbox: &[f32; 4],
    tile_y_offset: f32,
    tile_y_scale: f32,
    logit_thresh: f32,
) -> Option<Vec<u8>> {
    if mask_w == 0 || mask_h == 0 || mask.len() != mask_w * mask_h {
        return None;
    }
    let wf = mask_w as f32;
    let hf = mask_h as f32;
    let x0 = ((local_bbox[0] * wf).floor() as isize).clamp(0, mask_w as isize - 1) as usize;
    let y0 = ((local_bbox[1] * hf).floor() as isize).clamp(0, mask_h as isize - 1) as usize;
    let x1 = (((local_bbox[0] + local_bbox[2]) * wf).ceil() as isize).clamp(1, mask_w as isize) as usize;
    let y1 = (((local_bbox[1] + local_bbox[3]) * hf).ceil() as isize).clamp(1, mask_h as isize) as usize;
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if w == 0 || h == 0 {
        return None;
    }

    let mut runs = Vec::new();
    let mut cur_val = mask[y0 * mask_w + x0] > logit_thresh;
    let mut cur_len = 0usize;
    let first_val = u8::from(cur_val);
    for y in y0..y1 {
        let row = &mask[y * mask_w..(y + 1) * mask_w];
        for &val in &row[x0..x1] {
            let fg = val > logit_thresh;
            if fg == cur_val {
                cur_len += 1;
            } else {
                runs.push(cur_len.to_string());
                cur_val = fg;
                cur_len = 1;
            }
        }
    }
    if first_val == 0 && runs.is_empty() { return None; }
    runs.push(cur_len.to_string());
    Some(format!("{x0},{y0},{w},{h},{first_val},{tile_y_offset:.6},{tile_y_scale:.6},{mask_w},{mask_h}:{}", runs.join(",")).into_bytes())
}

/// 捆绑文字 RLE 与所属气泡 RLE（分隔符 `|B|`）
pub fn bundle_mask_rle(text_rle: Option<Vec<u8>>, bubble_rle: Option<Vec<u8>>) -> Option<Vec<u8>> {
    match (text_rle, bubble_rle) {
        (Some(mut t), Some(b)) => { t.extend_from_slice(b"|B|"); t.extend_from_slice(&b); Some(t) }
        (Some(t), None) => Some(t),
        _ => None,
    }
}

/// 拆分 `text_rle|B|bubble_rle`
pub fn split_mask_rle(raw: &[u8]) -> (&[u8], Option<&[u8]>) {
    if let Some(pos) = raw.windows(3).position(|w| w == b"|B|") {
        (&raw[..pos], Some(&raw[pos + 3..]))
    } else {
        (raw, None)
    }
}

/// 仅将单段 RLE 双线性上采样解码到目标尺寸缓冲（不做膨胀）
pub fn decode_rle_mask_buffer(rle: &[u8], out_w: u32, out_h: u32) -> Option<Vec<u8>> {
    let text_part = split_mask_rle(rle).0;
    let s = std::str::from_utf8(text_part).ok()?;
    let (hdr, body) = s.split_once(':')?;
    let parts: Vec<&str> = hdr.split(',').collect();
    if parts.len() < 7 { return None; }
    let (x0, y0, w, h, first, y_off, y_scale) = (
        parts[0].parse::<usize>().ok()?, parts[1].parse::<usize>().ok()?, parts[2].parse::<usize>().ok()?,
        parts[3].parse::<usize>().ok()?, parts[4].parse::<u8>().ok()?, parts[5].parse::<f32>().ok()?, parts[6].parse::<f32>().ok()?,
    );
    const MAX_RLE_DIM: usize = 4096;
    let mw = parts.get(7).and_then(|v| v.parse::<f32>().ok()).unwrap_or(288.0).max(1.0);
    let mh = parts.get(8).and_then(|v| v.parse::<f32>().ok()).unwrap_or(288.0).max(1.0);
    if !y_off.is_finite() || !y_scale.is_finite() || y_scale <= 0.0 || !mw.is_finite() || !mh.is_finite() {
        return None;
    }
    if w == 0 || h == 0 || w > MAX_RLE_DIM || h > MAX_RLE_DIM || out_w == 0 || out_h == 0 {
        return None;
    }
    let grid_len = w.checked_mul(h)?;

    let mut grid = vec![0u8; grid_len];
    let (mut idx, mut val) = (0usize, first != 0);
    for tok in body.split(',') {
        let cnt = tok.parse::<usize>().ok()?;
        let remaining = grid.len().saturating_sub(idx);
        if cnt > remaining { return None; }
        let end = idx + cnt;
        if val { grid[idx..end].fill(1); }
        idx = end;
        val = !val;
    }
    if idx != grid.len() { return None; }

    let mut raw = vec![0u8; (out_w * out_h) as usize];
    let mut wrote = false;
    let map_x0 = ((x0 as f32 / mw) * out_w as f32).floor() as i32;
    let map_x1 = (((x0 + w) as f32 / mw) * out_w as f32).ceil() as i32;
    let map_y0 = ((y_off + (y0 as f32 / mh) * y_scale) * out_h as f32).floor() as i32;
    let map_y1 = ((y_off + ((y0 + h) as f32 / mh) * y_scale) * out_h as f32).ceil() as i32;
    for py in map_y0.max(0)..map_y1.min(out_h as i32) {
        let local_yn = (((py as f32 + 0.5) / out_h as f32) - y_off) / y_scale.max(1e-6);
        let fy = (local_yn * mh - 0.5 - y0 as f32).clamp(0.0, (h - 1) as f32);
        let iy0 = fy.floor() as usize;
        let iy1 = (iy0 + 1).min(h - 1);
        let ty = fy - iy0 as f32;
        for px in map_x0.max(0)..map_x1.min(out_w as i32) {
            let fx = (((px as f32 + 0.5) / out_w as f32) * mw - 0.5 - x0 as f32).clamp(0.0, (w - 1) as f32);
            let ix0 = fx.floor() as usize;
            let ix1 = (ix0 + 1).min(w - 1);
            let tx = fx - ix0 as f32;
            let v00 = grid[iy0 * w + ix0] as f32;
            let v10 = grid[iy0 * w + ix1] as f32;
            let v01 = grid[iy1 * w + ix0] as f32;
            let v11 = grid[iy1 * w + ix1] as f32;
            let interp = (v00 * (1.0 - tx) + v10 * tx) * (1.0 - ty) + (v01 * (1.0 - tx) + v11 * tx) * ty;
            if interp >= 0.5 {
                raw[(py as u32 * out_w + px as u32) as usize] = 255;
                wrote = true;
            }
        }
    }
    wrote.then_some(raw)
}

/// 将带有整页切片偏移的 mask_rle 解码还原到目标宽高缓冲并向外膨胀 dilate_px 像素
pub fn decode_rle_to_mask(rle: &[u8], out_w: u32, out_h: u32, dilate_px: u32, dst: &mut [u8]) -> bool {
    if dst.len() != (out_w * out_h) as usize { return false; }
    let Some(raw) = decode_rle_mask_buffer(rle, out_w, out_h) else { return false };
    let final_mask = if dilate_px > 0 {
        crate::pipeline::mask_morph::dilate_disk_mask(&raw, out_w as usize, out_h as usize, dilate_px)
    } else {
        raw
    };
    for (d, m) in dst.iter_mut().zip(final_mask.into_iter()) {
        if m > 0 { *d = 255; }
    }
    true
}

#[test]
fn empty_segmentation_falls_back_to_saved_geometry() {
    assert!(mask_to_rle_sized(&[-1.0; 4], 2, 2, &[0., 0., 1., 1.], 0., 1.).is_none());
    assert!(!decode_rle_to_mask(b"0,0,2,2,0,0,1,2,2:4", 2, 2, 1, &mut [0; 4]));
}
