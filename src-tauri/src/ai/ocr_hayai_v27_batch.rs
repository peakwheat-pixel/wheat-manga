use std::collections::BTreeMap;

use ndarray::{s, Array1, Array2, Array3, Array4, ArrayD, ArrayViewD, IxDyn};
use ort::session::Session;
use ort::value::{TensorRef, ValueType};

use crate::ai::ocr_hayai_v27::{
    argmax_last_logit, patchify_crop, HayaiOcrV27, BOS_TOKEN_ID, EOS_TOKEN_ID, PAD_TOKEN_ID,
};
use crate::ai::ocr_rope::{build_mrope_pair, build_prefill_mask};
use crate::ai::traits::ImageBuffer;
use crate::error::{AppError, AppResult};

struct PatchedCrop {
    orig_idx: usize,
    nh: u32,
    nw: u32,
    patches: Array2<f32>,
}

struct EncodedCrop {
    orig_idx: usize,
    wo: usize,
    m_vis: usize,
    vis_emb: Array2<f32>,
    depth_res: Array3<f32>,
}

/// 探测 ORT Session 指定输入第 0 维是否为动态批维（`-1`），以向后兼容旧单样本 ONNX
pub(crate) fn session_input_has_dynamic_batch(session: &Session, input_name: &str) -> bool {
    session.inputs().iter().find(|o| o.name() == input_name).is_some_and(|o| {
        matches!(o.dtype(), ValueType::Tensor { shape, .. } if shape.first().copied() == Some(-1))
    })
}

/// 构造批量 Prefill 阶段注意力掩膜 `[B, 1, m_max + 1, m_max + 1]`，屏蔽填充视觉列及 BOS（填充行保留自环防 softmax NaN）
pub(crate) fn build_batched_prefill_mask(m_vis_list: &[usize], m_max: usize) -> Array4<f32> {
    let b = m_vis_list.len();
    let total = m_max + 1;
    let mut mask = Array4::<f32>::from_elem((b, 1, total, total), f32::NEG_INFINITY);
    for (bi, &m_i) in m_vis_list.iter().enumerate() {
        for r in 0..m_i {
            for c in 0..m_i { mask[[bi, 0, r, c]] = 0.0; }
        }
        for r in m_i..m_max { mask[[bi, 0, r, r]] = 0.0; }
        for c in 0..m_i { mask[[bi, 0, m_max, c]] = 0.0; }
        mask[[bi, 0, m_max, m_max]] = 0.0;
    }
    mask
}

/// 构造批量自回归解码注意力掩膜 `[B, 1, 1, kv_total]`，屏蔽各样本 `[m_i..m_max]` 填充视觉列
pub(crate) fn build_batched_decode_mask(m_vis_list: &[usize], m_max: usize, kv_total: usize) -> Array4<f32> {
    let mut mask = Array4::<f32>::zeros((m_vis_list.len(), 1, 1, kv_total));
    for (bi, &m_i) in m_vis_list.iter().enumerate() {
        for c in m_i..m_max.min(kv_total) {
            mask[[bi, 0, 0, c]] = f32::NEG_INFINITY;
        }
    }
    mask
}

fn argmax_batch_rows(logits: &ArrayViewD<'_, f32>, b_cnt: usize) -> Vec<i64> {
    if logits.ndim() <= 1 || b_cnt == 1 {
        return vec![argmax_last_logit(logits); b_cnt];
    }
    (0..b_cnt).map(|bi| argmax_last_logit(&logits.slice(s![bi, ..]).into_dyn())).collect()
}

fn run_vision_chunk(vs: &mut Session, chunk: &[&PatchedCrop]) -> AppResult<Vec<EncodedCrop>> {
    let (nh, nw) = (chunk[0].nh, chunk[0].nw);
    let n_patches = (nh * nw) as usize;
    let b = chunk.len();
    let mut pix = Array3::<f32>::zeros((b, n_patches, 768));
    for (bi, item) in chunk.iter().enumerate() {
        pix.slice_mut(s![bi, .., ..]).assign(&item.patches);
    }
    let grid = Array1::from_vec(vec![nh as i64, nw as i64]);
    let outs = vs.run(ort::inputs![
        "pixel_values" => TensorRef::from_array_view(pix.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        "grid" => TensorRef::from_array_view(grid.view()).map_err(|e| AppError::Validation(e.to_string()))?,
    ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 vision 推理失败: {e}")))?;
    let ve = outs["vis_emb"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?;
    let dr = outs["depth_res"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?;
    let (ho, wo) = ((nh as usize).div_ceil(2), (nw as usize).div_ceil(2));
    let m_vis = ho * wo;
    let mut out = Vec::with_capacity(b);
    for (bi, item) in chunk.iter().enumerate() {
        out.push(EncodedCrop {
            orig_idx: item.orig_idx, wo, m_vis,
            vis_emb: ve.slice(s![bi, .., ..]).to_owned().into_dimensionality::<ndarray::Ix2>().map_err(|e| AppError::Validation(e.to_string()))?,
            depth_res: dr.slice(s![.., bi, .., ..]).to_owned().into_dimensionality::<ndarray::Ix3>().map_err(|e| AppError::Validation(e.to_string()))?,
        });
    }
    Ok(out)
}

fn decode_one_encoded(ocr: &HayaiOcrV27, ds: &mut Session, enc: &EncodedCrop) -> AppResult<String> {
    let m_vis = enc.m_vis;
    let vis_3 = enc.vis_emb.view().insert_axis(ndarray::Axis(0));
    let dep_4 = enc.depth_res.view().insert_axis(ndarray::Axis(1));
    let mut cos = Array3::<f32>::zeros((1, m_vis + 1, 32));
    let mut sin = Array3::<f32>::zeros((1, m_vis + 1, 32));
    for idx in 0..m_vis {
        let (c, s) = build_mrope_pair((idx / enc.wo) as f32, (idx % enc.wo) as f32);
        cos.slice_mut(s![0, idx, ..]).assign(&Array1::from_vec(c.to_vec()));
        sin.slice_mut(s![0, idx, ..]).assign(&Array1::from_vec(s.to_vec()));
    }
    let (bc, bs) = build_mrope_pair(ocr.text_rope_offset, ocr.text_rope_offset);
    cos.slice_mut(s![0, m_vis, ..]).assign(&Array1::from_vec(bc.to_vec()));
    sin.slice_mut(s![0, m_vis, ..]).assign(&Array1::from_vec(bs.to_vec()));

    let mask0 = build_prefill_mask(m_vis);
    let tok0 = Array2::from_elem((1, 1), BOS_TOKEN_ID);
    let empty_past = ArrayD::<f32>::zeros(IxDyn(&[24, 1, 2, 0, 64]));
    let (mut next_tok, mut past) = {
        let outs = ds.run(ort::inputs![
            "vision" => TensorRef::from_array_view(vis_3).map_err(|e| AppError::Validation(e.to_string()))?,
            "depth_res" => TensorRef::from_array_view(dep_4).map_err(|e| AppError::Validation(e.to_string()))?,
            "tokens" => TensorRef::from_array_view(tok0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "cos" => TensorRef::from_array_view(cos.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "sin" => TensorRef::from_array_view(sin.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "mask" => TensorRef::from_array_view(mask0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "past" => TensorRef::from_array_view(empty_past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 prefill 失败: {e}")))?;
        (
            argmax_last_logit(&outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?),
            outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned(),
        )
    };

    let (vis_empty, dep_empty) = (Array3::<f32>::zeros((1, 0, 512)), ArrayD::<f32>::zeros(IxDyn(&[12, 1, 0, 512])));
    let mut generated = Vec::new();
    for step in 1..=ocr.max_new_tokens {
        if next_tok == EOS_TOKEN_ID || next_tok == PAD_TOKEN_ID { break; }
        generated.push(next_tok as u32);
        if step == ocr.max_new_tokens { break; }
        let (sc, ss) = build_mrope_pair(ocr.text_rope_offset + step as f32, ocr.text_rope_offset + step as f32);
        let tok_s = Array2::from_elem((1, 1), next_tok);
        let cos_s = Array3::from_shape_vec((1, 1, 32), sc.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
        let sin_s = Array3::from_shape_vec((1, 1, 32), ss.to_vec()).map_err(|e| AppError::Validation(e.to_string()))?;
        let mask_s = Array4::<f32>::zeros((1, 1, 1, past.shape().get(3).copied().unwrap_or(0) + 1));
        let outs = ds.run(ort::inputs![
            "vision" => TensorRef::from_array_view(vis_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "depth_res" => TensorRef::from_array_view(dep_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "tokens" => TensorRef::from_array_view(tok_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "cos" => TensorRef::from_array_view(cos_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "sin" => TensorRef::from_array_view(sin_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "mask" => TensorRef::from_array_view(mask_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "past" => TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 decode 失败: {e}")))?;
        next_tok = argmax_last_logit(&outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?);
        past = outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
    }
    Ok(ocr.tokenizer.decode(&generated, true).map_err(|e| AppError::Validation(e.to_string()))?.trim().to_string())
}

fn decode_batch_chunk(ocr: &HayaiOcrV27, ds: &mut Session, chunk: &[&EncodedCrop]) -> AppResult<Vec<String>> {
    let b = chunk.len();
    let m_vis_list: Vec<usize> = chunk.iter().map(|e| e.m_vis).collect();
    let m_max = *m_vis_list.iter().max().unwrap_or(&0);
    let mut vis_b = Array3::<f32>::zeros((b, m_max, 512));
    let mut dep_b = Array4::<f32>::zeros((12, b, m_max, 512));
    let mut cos_b = Array3::<f32>::from_elem((b, m_max + 1, 32), 1.0);
    let mut sin_b = Array3::<f32>::zeros((b, m_max + 1, 32));
    let (bc, bs) = build_mrope_pair(ocr.text_rope_offset, ocr.text_rope_offset);
    for (bi, enc) in chunk.iter().enumerate() {
        vis_b.slice_mut(s![bi, ..enc.m_vis, ..]).assign(&enc.vis_emb);
        dep_b.slice_mut(s![.., bi, ..enc.m_vis, ..]).assign(&enc.depth_res);
        for idx in 0..enc.m_vis {
            let (c, sn) = build_mrope_pair((idx / enc.wo) as f32, (idx % enc.wo) as f32);
            cos_b.slice_mut(s![bi, idx, ..]).assign(&Array1::from_vec(c.to_vec()));
            sin_b.slice_mut(s![bi, idx, ..]).assign(&Array1::from_vec(sn.to_vec()));
        }
        cos_b.slice_mut(s![bi, m_max, ..]).assign(&Array1::from_vec(bc.to_vec()));
        sin_b.slice_mut(s![bi, m_max, ..]).assign(&Array1::from_vec(bs.to_vec()));
    }
    let mask0 = build_batched_prefill_mask(&m_vis_list, m_max);
    let tok0 = Array2::from_elem((b, 1), BOS_TOKEN_ID);
    let empty_past = ArrayD::<f32>::zeros(IxDyn(&[24, b, 2, 0, 64]));
    let (mut next_toks, mut past) = {
        let outs = ds.run(ort::inputs![
            "vision" => TensorRef::from_array_view(vis_b.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "depth_res" => TensorRef::from_array_view(dep_b.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "tokens" => TensorRef::from_array_view(tok0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "cos" => TensorRef::from_array_view(cos_b.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "sin" => TensorRef::from_array_view(sin_b.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "mask" => TensorRef::from_array_view(mask0.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "past" => TensorRef::from_array_view(empty_past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 batch prefill 失败: {e}")))?;
        (
            argmax_batch_rows(&outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?, b),
            outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned(),
        )
    };
    let (vis_empty, dep_empty) = (Array3::<f32>::zeros((b, 0, 512)), ArrayD::<f32>::zeros(IxDyn(&[12, b, 0, 512])));
    let (mut generated, mut finished) = (vec![Vec::new(); b], vec![false; b]);

    for step in 1..=ocr.max_new_tokens {
        for bi in 0..b {
            if !finished[bi] {
                if next_toks[bi] == EOS_TOKEN_ID || next_toks[bi] == PAD_TOKEN_ID { finished[bi] = true; }
                else { generated[bi].push(next_toks[bi] as u32); }
            }
        }
        if finished.iter().all(|&f| f) || step == ocr.max_new_tokens { break; }
        let (sc, ss) = build_mrope_pair(ocr.text_rope_offset + step as f32, ocr.text_rope_offset + step as f32);
        let tok_s = Array2::from_shape_fn((b, 1), |(bi, _)| if finished[bi] { PAD_TOKEN_ID } else { next_toks[bi] });
        let cos_s = Array3::from_shape_fn((b, 1, 32), |(_, _, j)| sc[j]);
        let sin_s = Array3::from_shape_fn((b, 1, 32), |(_, _, j)| ss[j]);
        let mask_s = build_batched_decode_mask(&m_vis_list, m_max, past.shape().get(3).copied().unwrap_or(0) + 1);
        let outs = ds.run(ort::inputs![
            "vision" => TensorRef::from_array_view(vis_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "depth_res" => TensorRef::from_array_view(dep_empty.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "tokens" => TensorRef::from_array_view(tok_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "cos" => TensorRef::from_array_view(cos_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "sin" => TensorRef::from_array_view(sin_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "mask" => TensorRef::from_array_view(mask_s.view()).map_err(|e| AppError::Validation(e.to_string()))?,
            "past" => TensorRef::from_array_view(past.view()).map_err(|e| AppError::Validation(e.to_string()))?,
        ]).map_err(|e| AppError::Validation(format!("Hayai v2.7 batch decode 失败: {e}")))?;
        next_toks = argmax_batch_rows(&outs["logits"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?, b);
        past = outs["present"].try_extract_array::<f32>().map_err(|e| AppError::Validation(e.to_string()))?.to_owned();
    }
    generated.iter().map(|ids| Ok(ocr.tokenizer.decode(ids, true).map_err(|e| AppError::Validation(e.to_string()))?.trim().to_string())).collect()
}

/// 按 `(nh, nw)` 成批编码视觉特征，再按 `m_vis` 升序分批执行带精确掩膜的并发解码
pub(crate) fn recognize_batch_dynamic(ocr: &HayaiOcrV27, crops: &[ImageBuffer], results: &mut [Result<String, String>]) -> AppResult<()> {
    let mut grouped: BTreeMap<(u32, u32), Vec<PatchedCrop>> = BTreeMap::new();
    for (i, crop) in crops.iter().enumerate() {
        if crop.width == 0 || crop.height == 0 || crop.rgb.is_empty() { continue; }
        match patchify_crop(crop, ocr.max_patches, ocr.min_patches) {
            Ok((patches, nh, nw)) => grouped.entry((nh, nw)).or_default().push(PatchedCrop { orig_idx: i, nh, nw, patches }),
            Err(e) => results[i] = Err(e.to_string()),
        }
    }
    let vision_bs = if ocr.vision_dynamic_batch { ocr.max_batch_size } else { 1 };
    let mut encoded = Vec::new();
    {
        let mut vs = ocr.vision.lock().map_err(|_| AppError::Channel("Hayai v2.7 vision 锁异常".to_string()))?;
        for items in grouped.values() {
            for chunk in items.chunks(vision_bs) {
                let refs: Vec<&PatchedCrop> = chunk.iter().collect();
                match run_vision_chunk(&mut vs, &refs) {
                    Ok(mut list) => encoded.append(&mut list),
                    Err(_) => for single in refs {
                        match run_vision_chunk(&mut vs, &[single]) {
                            Ok(mut list) => encoded.append(&mut list),
                            Err(e) => results[single.orig_idx] = Err(e.to_string()),
                        }
                    },
                }
            }
        }
    }
    encoded.sort_by_key(|e| (e.m_vis, e.orig_idx));
    let dec_bs = if ocr.decoder_dynamic_batch { ocr.max_batch_size } else { 1 };
    let mut ds = ocr.decoder.lock().map_err(|_| AppError::Channel("Hayai v2.7 decoder 锁异常".to_string()))?;
    for chunk in encoded.chunks(dec_bs) {
        if chunk.len() == 1 {
            results[chunk[0].orig_idx] = decode_one_encoded(ocr, &mut ds, &chunk[0]).map_err(|e| e.to_string());
        } else {
            let refs: Vec<&EncodedCrop> = chunk.iter().collect();
            match decode_batch_chunk(ocr, &mut ds, &refs) {
                Ok(texts) => for (enc, txt) in chunk.iter().zip(texts) { results[enc.orig_idx] = Ok(txt); },
                Err(_) => for enc in chunk {
                    results[enc.orig_idx] = decode_one_encoded(ocr, &mut ds, enc).map_err(|e| e.to_string());
                },
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batched_masks_match_single_and_prevent_nan() {
        assert_eq!(build_batched_prefill_mask(&[6], 6).slice(s![0, .., .., ..]), build_prefill_mask(6).slice(s![0, .., .., ..]));
        let pm = build_batched_prefill_mask(&[3, 5], 5);
        for bi in 0..2 {
            for r in 0..6 {
                assert!((0..6).any(|c| pm[[bi, 0, r, c]] == 0.0), "行 {r} 全为 -inf 会导致 NaN");
            }
        }
        assert!(pm[[0, 0, 0, 3]].is_infinite() && pm[[0, 0, 5, 4]].is_infinite());
        assert_eq!(pm[[0, 0, 5, 2]], 0.0);
        let dm = build_batched_decode_mask(&[3, 5], 5, 8);
        assert!(dm[[0, 0, 0, 3]].is_infinite() && dm[[0, 0, 0, 4]].is_infinite());
        assert_eq!(dm[[0, 0, 0, 2]], 0.0);
        assert_eq!(dm[[0, 0, 0, 5]], 0.0);
        assert!(dm.slice(s![1, .., .., ..]).iter().all(|&v| v == 0.0));
    }
}
