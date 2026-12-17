use std::collections::BTreeMap;

use ndarray::{s, Array1, Array2, Array3, Array4, ArrayD, ArrayViewD, Axis, Ix2, Ix3, IxDyn};
use ort::session::Session;
use ort::value::{TensorRef, ValueType};

use crate::ai::ocr_hayai_v27::{
    argmax_last_logit, extract_f32, patchify_crop, run_decoder_step, HayaiOcrV27, BOS_TOKEN_ID,
    EOS_TOKEN_ID, PAD_TOKEN_ID,
};
use crate::ai::ocr_rope::build_mrope_pair;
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

/// 探测 ORT Session 指定输入指定轴是否为动态批维（`-1`），以向后兼容旧单样本 ONNX
pub(crate) fn session_input_has_dynamic_axis(session: &Session, input_name: &str, axis: usize) -> bool {
    session.inputs().iter().find(|o| o.name() == input_name).is_some_and(|o| {
        matches!(o.dtype(), ValueType::Tensor { shape, .. } if shape.get(axis).copied() == Some(-1))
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

pub(crate) fn argmax_batch_rows(logits: &ArrayViewD<'_, f32>, b_cnt: usize) -> AppResult<Vec<i64>> {
    if b_cnt == 0 {
        return Ok(Vec::new());
    }
    let sh = logits.shape();
    match logits.ndim() {
        1 if b_cnt == 1 && !logits.is_empty() => Ok(vec![argmax_last_logit(logits)]),
        2 if sh[0] == b_cnt && sh[1] > 0 => {
            Ok((0..b_cnt).map(|bi| argmax_last_logit(&logits.index_axis(Axis(0), bi).into_dyn())).collect())
        }
        3 if sh[0] == b_cnt && sh[1] == 1 && sh[2] > 0 => {
            Ok((0..b_cnt).map(|bi| argmax_last_logit(&logits.index_axis(Axis(0), bi).into_dyn())).collect())
        }
        _ => Err(AppError::Validation(format!(
            "Hayai v2.7 batch logits 维度异常: {:?}, expected B={b_cnt}",
            sh
        ))),
    }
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
    let ve = extract_f32(&outs, "vis_emb")?;
    let dr = extract_f32(&outs, "depth_res")?;
    let (ho, wo) = ((nh as usize).div_ceil(2), (nw as usize).div_ceil(2));
    let m_vis = ho * wo;
    if ve.shape() != [b, m_vis, 512] || dr.shape() != [12, b, m_vis, 512] {
        return Err(AppError::Validation(format!(
            "Hayai v2.7 vision 输出维度异常: vis_emb={:?}, depth_res={:?}, expected B={b}, M={m_vis}",
            ve.shape(), dr.shape()
        )));
    }
    let mut out = Vec::with_capacity(b);
    for (bi, item) in chunk.iter().enumerate() {
        out.push(EncodedCrop {
            orig_idx: item.orig_idx, wo, m_vis,
            vis_emb: ve.slice(s![bi, .., ..]).to_owned().into_dimensionality::<Ix2>().map_err(|e| AppError::Validation(e.to_string()))?,
            depth_res: dr.slice(s![.., bi, .., ..]).to_owned().into_dimensionality::<Ix3>().map_err(|e| AppError::Validation(e.to_string()))?,
        });
    }
    Ok(out)
}

fn decode_one_logged(ocr: &HayaiOcrV27, ds: &mut Session, enc: &EncodedCrop) -> Result<String, String> {
    ocr.decode_single_vision(
        ds, enc.vis_emb.view().insert_axis(Axis(0)), enc.depth_res.view().insert_axis(Axis(1)), enc.wo, enc.m_vis,
    ).map_err(|e| {
        eprintln!("[ocr] Hayai v2.7 第 {} 框识别失败: {e}", enc.orig_idx);
        e.to_string()
    })
}

fn validate_past_shape(past: &ArrayD<f32>, b: usize) -> AppResult<()> {
    let sh = past.shape();
    if sh.len() == 5 && sh[1] == b { return Ok(()); }
    Err(AppError::Validation(format!("Hayai v2.7 batch past 维度异常: {sh:?}, expected B={b}")))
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
    #[cfg(feature = "cuda")]
    if ocr.decoder_on_cuda {
        match crate::ai::ocr_hayai_v27_iobind::decode_batch_cuda_iobind(
            ds, vis_b.clone(), dep_b.clone(), cos_b.clone(), sin_b.clone(),
            &m_vis_list, m_max, ocr.max_new_tokens, ocr.text_rope_offset,
        ) {
            Ok(seqs) => return seqs.iter().map(|ids| Ok(ocr.tokenizer.decode(ids, true).map_err(|e| AppError::Validation(e.to_string()))?.trim().to_string())).collect(),
            Err(e) => eprintln!("[ocr] Hayai v2.7 CUDA IoBinding 回退普通批解码: {e}"),
        }
    }
    let mask0 = build_batched_prefill_mask(&m_vis_list, m_max);
    let tok0 = Array2::from_elem((b, 1), BOS_TOKEN_ID);
    let empty_past = ArrayD::<f32>::zeros(IxDyn(&[24, b, 2, 0, 64]));
    let (logits0, mut past) = run_decoder_step(
        ds, vis_b.view(), dep_b.view().into_dyn(), &tok0, &cos_b, &sin_b, &mask0, &empty_past, "batch prefill",
    )?;
    validate_past_shape(&past, b)?;
    let mut next_toks = argmax_batch_rows(&logits0.view(), b)?;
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
        let mask_s = build_batched_decode_mask(&m_vis_list, m_max, past.shape()[3] + 1);
        let (logits_s, next_past) = run_decoder_step(
            ds, vis_empty.view(), dep_empty.view(), &tok_s, &cos_s, &sin_s, &mask_s, &past, "batch decode",
        )?;
        validate_past_shape(&next_past, b)?;
        next_toks = argmax_batch_rows(&logits_s.view(), b)?;
        past = next_past;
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
            Err(e) => {
                eprintln!("[ocr] Hayai v2.7 第 {i} 框预处理失败: {e}");
                results[i] = Err(e.to_string());
            }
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
                    Err(e) if refs.len() == 1 => {
                        eprintln!("[ocr] Hayai v2.7 第 {} 框 vision 推理失败: {e}", refs[0].orig_idx);
                        results[refs[0].orig_idx] = Err(e.to_string());
                    }
                    Err(e) => {
                        eprintln!("[ocr] Hayai v2.7 batch vision (B={}) 失败，回退单框推理: {e}", refs.len());
                        for single in refs {
                            match run_vision_chunk(&mut vs, &[single]) {
                                Ok(mut list) => encoded.append(&mut list),
                                Err(err) => {
                                    eprintln!("[ocr] Hayai v2.7 第 {} 框 vision 推理失败: {err}", single.orig_idx);
                                    results[single.orig_idx] = Err(err.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    encoded.sort_by_key(|e| (e.m_vis, e.orig_idx));
    let dec_bs = if ocr.decoder_dynamic_batch { ocr.max_batch_size } else { 1 };
    let mut ds = ocr.decoder.lock().map_err(|_| AppError::Channel("Hayai v2.7 decoder 锁异常".to_string()))?;
    for chunk in encoded.chunks(dec_bs) {
        if chunk.len() == 1 {
            results[chunk[0].orig_idx] = decode_one_logged(ocr, &mut ds, &chunk[0]);
        } else {
            let refs: Vec<&EncodedCrop> = chunk.iter().collect();
            match decode_batch_chunk(ocr, &mut ds, &refs) {
                Ok(texts) => for (enc, txt) in chunk.iter().zip(texts) { results[enc.orig_idx] = Ok(txt); },
                Err(e) => {
                    eprintln!("[ocr] Hayai v2.7 batch decoder (B={}) 失败，回退单框推理: {e}", refs.len());
                    for enc in chunk { results[enc.orig_idx] = decode_one_logged(ocr, &mut ds, enc); }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ocr_rope::build_prefill_mask;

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

    #[test]
    fn argmax_batch_rows_validates_shape_and_selects_per_row() {
        let a2 = Array2::from_shape_vec((2, 4), vec![0.1, 0.9, 0.2, 0.0, 0.3, 0.1, 0.4, 0.8]).unwrap().into_dyn();
        assert_eq!(argmax_batch_rows(&a2.view(), 2).unwrap(), vec![1, 3]);
        assert!(argmax_batch_rows(&a2.view(), 3).is_err());

        let a3 = Array3::from_shape_vec((2, 1, 3), vec![0.2, 0.5, 0.1, 0.9, 0.3, 0.4]).unwrap().into_dyn();
        assert_eq!(argmax_batch_rows(&a3.view(), 2).unwrap(), vec![1, 0]);
        let a3_bad = Array3::<f32>::zeros((2, 2, 3)).into_dyn();
        assert!(argmax_batch_rows(&a3_bad.view(), 2).is_err());

        let a1 = Array1::from_vec(vec![0.1, 0.7, 0.3]).into_dyn();
        assert_eq!(argmax_batch_rows(&a1.view(), 1).unwrap(), vec![1]);
        assert!(argmax_batch_rows(&a1.view(), 2).is_err());
    }
}
