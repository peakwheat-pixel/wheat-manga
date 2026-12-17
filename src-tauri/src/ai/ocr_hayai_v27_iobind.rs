//! Hayai OCR v2.7 解码器 ORT IoBinding 加速：将 KV-Cache (`past` / `present`) 全程留在 CUDA 显存，
//! 每步仅把极小的 `logits` 拷回 CPU 做 argmax，彻底消除自回归循环中的 PCIe 往返拷贝。

#[cfg(feature = "cuda")]
use ndarray::{Array2, Array3, Array4, ArrayD, IxDyn};
#[cfg(feature = "cuda")]
use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
#[cfg(feature = "cuda")]
use ort::session::Session;
#[cfg(feature = "cuda")]
use ort::value::{DynValue, Tensor, ValueType};

#[cfg(feature = "cuda")]
use crate::ai::ocr_hayai_v27::{BOS_TOKEN_ID, EOS_TOKEN_ID, PAD_TOKEN_ID};
#[cfg(feature = "cuda")]
use crate::ai::ocr_hayai_v27_batch::{
    argmax_batch_rows, build_batched_decode_mask, build_batched_prefill_mask,
};
#[cfg(feature = "cuda")]
use crate::ai::ocr_rope::build_mrope_pair;
#[cfg(feature = "cuda")]
use crate::error::{AppError, AppResult};

#[cfg(feature = "cuda")]
fn oe(stage: &str, e: ort::Error) -> AppError {
    AppError::Validation(format!("Hayai v2.7 IoBinding {stage} 失败: {e}"))
}

#[cfg(feature = "cuda")]
fn present_kv_len(val: &DynValue, expected_b: usize) -> AppResult<usize> {
    match val.dtype() {
        ValueType::Tensor { shape, .. }
            if shape.len() == 5 && shape[1] == expected_b as i64 && shape[3] >= 0 =>
        {
            Ok(shape[3] as usize)
        }
        other => Err(AppError::Validation(format!(
            "Hayai v2.7 IoBinding present 维度异常: {other:?}, expected B={expected_b}"
        ))),
    }
}

#[cfg(feature = "cuda")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_batch_cuda_iobind(
    ds: &mut Session,
    vis_b: Array3<f32>,
    dep_b: Array4<f32>,
    cos_b: Array3<f32>,
    sin_b: Array3<f32>,
    m_vis_list: &[usize],
    m_max: usize,
    max_new_tokens: usize,
    text_rope_offset: f32,
) -> AppResult<Vec<Vec<u32>>> {
    let b = m_vis_list.len();
    let cuda_mem = MemoryInfo::new(AllocationDevice::CUDA, 0, AllocatorType::Device, MemoryType::Default)
        .map_err(|e| oe("cuda mem_info", e))?;
    let cpu_mem = MemoryInfo::new(AllocationDevice::CPU, 0, AllocatorType::Device, MemoryType::Default)
        .map_err(|e| oe("cpu mem_info", e))?;

    let mut binding = ds.create_binding().map_err(|e| oe("create_binding", e))?;

    let vis_t = Tensor::from_array(vis_b).map_err(|e| oe("vis tensor", e))?;
    let dep_t = Tensor::from_array(dep_b.into_dyn()).map_err(|e| oe("dep tensor", e))?;
    let tok0_t = Tensor::from_array(Array2::from_elem((b, 1), BOS_TOKEN_ID)).map_err(|e| oe("tok0", e))?;
    let cos0_t = Tensor::from_array(cos_b).map_err(|e| oe("cos0", e))?;
    let sin0_t = Tensor::from_array(sin_b).map_err(|e| oe("sin0", e))?;
    let mask0_t = Tensor::from_array(build_batched_prefill_mask(m_vis_list, m_max)).map_err(|e| oe("mask0", e))?;
    let empty_past_t = Tensor::from_array(ArrayD::<f32>::zeros(IxDyn(&[24, b, 2, 0, 64]))).map_err(|e| oe("past0", e))?;

    binding.bind_input("vision", &vis_t).map_err(|e| oe("bind vis", e))?;
    binding.bind_input("depth_res", &dep_t).map_err(|e| oe("bind dep", e))?;
    binding.bind_input("tokens", &tok0_t).map_err(|e| oe("bind tok0", e))?;
    binding.bind_input("cos", &cos0_t).map_err(|e| oe("bind cos0", e))?;
    binding.bind_input("sin", &sin0_t).map_err(|e| oe("bind sin0", e))?;
    binding.bind_input("mask", &mask0_t).map_err(|e| oe("bind mask0", e))?;
    binding.bind_input("past", &empty_past_t).map_err(|e| oe("bind past0", e))?;
    binding.bind_output_to_device("logits", &cpu_mem).map_err(|e| oe("bind logits out", e))?;
    binding.bind_output_to_device("present", &cuda_mem).map_err(|e| oe("bind present out", e))?;

    let (mut next_toks, mut present_gpu, mut kv_len) = {
        let mut outs = ds.run_binding(&binding).map_err(|e| oe("prefill", e))?;
        let logits_arr = outs
            .get("logits")
            .ok_or_else(|| AppError::Validation("Hayai v2.7 IoBinding 缺少 logits 输出".into()))?
            .try_extract_array::<f32>()
            .map_err(|e| oe("extract logits0", e))?;
        let toks = argmax_batch_rows(&logits_arr, b)?;
        let present = outs
            .remove("present")
            .ok_or_else(|| AppError::Validation("Hayai v2.7 IoBinding 缺少 present 输出".into()))?;
        let len = present_kv_len(&present, b)?;
        (toks, present, len)
    };

    // 自回归解码阶段视觉输入恒为空，仅绑定一次，不再每步重复分配与传输
    let vis_empty_t = Tensor::from_array(Array3::<f32>::zeros((b, 0, 512))).map_err(|e| oe("vis_empty", e))?;
    let dep_empty_t = Tensor::from_array(ArrayD::<f32>::zeros(IxDyn(&[12, b, 0, 512]))).map_err(|e| oe("dep_empty", e))?;
    binding.bind_input("vision", &vis_empty_t).map_err(|e| oe("bind vis_empty", e))?;
    binding.bind_input("depth_res", &dep_empty_t).map_err(|e| oe("bind dep_empty", e))?;

    let (mut generated, mut finished) = (vec![Vec::new(); b], vec![false; b]);
    for step in 1..=max_new_tokens {
        for bi in 0..b {
            if !finished[bi] {
                if next_toks[bi] == EOS_TOKEN_ID || next_toks[bi] == PAD_TOKEN_ID {
                    finished[bi] = true;
                } else {
                    generated[bi].push(next_toks[bi] as u32);
                }
            }
        }
        if finished.iter().all(|&f| f) || step == max_new_tokens {
            break;
        }
        let (sc, ss) = build_mrope_pair(text_rope_offset + step as f32, text_rope_offset + step as f32);
        let tok_t = Tensor::from_array(Array2::from_shape_fn((b, 1), |(bi, _)| {
            if finished[bi] { PAD_TOKEN_ID } else { next_toks[bi] }
        }))
        .map_err(|e| oe("tok_s", e))?;
        let cos_t = Tensor::from_array(Array3::from_shape_fn((b, 1, 32), |(_, _, j)| sc[j]))
            .map_err(|e| oe("cos_s", e))?;
        let sin_t = Tensor::from_array(Array3::from_shape_fn((b, 1, 32), |(_, _, j)| ss[j]))
            .map_err(|e| oe("sin_s", e))?;
        let mask_t = Tensor::from_array(build_batched_decode_mask(m_vis_list, m_max, kv_len + 1))
            .map_err(|e| oe("mask_s", e))?;

        binding.bind_input("tokens", &tok_t).map_err(|e| oe("bind tok_s", e))?;
        binding.bind_input("cos", &cos_t).map_err(|e| oe("bind cos_s", e))?;
        binding.bind_input("sin", &sin_t).map_err(|e| oe("bind sin_s", e))?;
        binding.bind_input("mask", &mask_t).map_err(|e| oe("bind mask_s", e))?;
        binding.bind_input("past", &present_gpu).map_err(|e| oe("bind past_gpu", e))?;
        binding.bind_output_to_device("logits", &cpu_mem).map_err(|e| oe("rebind logits", e))?;
        binding.bind_output_to_device("present", &cuda_mem).map_err(|e| oe("rebind present", e))?;

        let (toks, next_present, next_len) = {
            let mut outs = ds.run_binding(&binding).map_err(|e| oe("decode", e))?;
            let logits_arr = outs
                .get("logits")
                .ok_or_else(|| AppError::Validation("Hayai v2.7 IoBinding 缺少 logits 输出".into()))?
                .try_extract_array::<f32>()
                .map_err(|e| oe("extract logits_s", e))?;
            let toks = argmax_batch_rows(&logits_arr, b)?;
            let present = outs
                .remove("present")
                .ok_or_else(|| AppError::Validation("Hayai v2.7 IoBinding 缺少 present 输出".into()))?;
            let len = present_kv_len(&present, b)?;
            (toks, present, len)
        };
        next_toks = toks;
        present_gpu = next_present;
        kv_len = next_len;
    }

    Ok(generated)
}
