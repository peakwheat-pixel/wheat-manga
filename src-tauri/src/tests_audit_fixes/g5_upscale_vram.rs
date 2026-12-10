//! G5 审核修复回归：超分输出像素上限（NM-010）、未指定倍率时回落到模型默认倍率（NM-011）、
//! 分块擦除拒绝尺寸不匹配的掩膜（NM-035）。NM-036 是删除死代码，由验收 grep 覆盖。
//! `OrtUpscaler` 需要真实的 ONNX 会话，单测里构造不出来，所以经由它调用的纯函数与 `upscale_tiled_with` 验证。

use crate::ai::inpaint_tiling::run_tiled_inpaint;
use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::ai::upscale_ort::{check_output_budget, resolve_upscale_scale, upscale_tiled_with};
use crate::error::{AppError, AppResult};

fn gray(width: u32, height: u32) -> ImageBuffer {
    ImageBuffer { width, height, rgb: vec![120_u8; (width as usize) * (height as usize) * 3] }
}

/// 最近邻放大 k 倍的假超分瓦片推理
fn scale_tile(k: u32) -> impl Fn(&ImageBuffer) -> AppResult<(u32, u32, Vec<f32>)> {
    move |tile| {
        let (w, h) = (tile.width, tile.height);
        let mut out = Vec::with_capacity((w as usize) * (h as usize) * (k * k * 3) as usize);
        for y in 0..h * k {
            for x in 0..w * k {
                let src = (((y / k) * w + x / k) * 3) as usize;
                out.extend_from_slice(&[tile.rgb[src] as f32, tile.rgb[src + 1] as f32, tile.rgb[src + 2] as f32]);
            }
        }
        Ok((w * k, h * k, out))
    }
}

#[test]
fn upscale_rejects_oversized_output() {
    // 65536×128 的输入按 4 倍输出是 262144×512 ≈ 1.34 亿像素，超过 1.28 亿的上限；
    // 首块只有 512×128，所以拒绝发生在分配整幅累加缓冲之前
    let input = gray(65_536, 128);
    let err = upscale_tiled_with(&input, 4, 512, 32, scale_tile(4)).err().expect("输出超过上限时必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("超过上限") && err.to_string().contains("关闭超分"), "应提示降低倍率或关闭超分: {err}");

    assert!(check_output_budget(16_000, 8_000).is_ok(), "恰好等于上限（1.28 亿像素）应允许");
    assert!(check_output_budget(16_000, 8_001).is_err(), "超过上限一个像素也应拒绝");
    // 小图照常超分，不受上限影响
    let small = upscale_tiled_with(&gray(600, 300), 4, 512, 32, scale_tile(4)).unwrap();
    assert_eq!((small.width, small.height), (2400, 1200));
}

#[test]
fn upscale_uses_default_scale_when_unspecified() {
    // 模型声明 defaults.scale = 2，导出路径以 0 调用
    assert_eq!(resolve_upscale_scale(0, 2), 2);
    assert_eq!(resolve_upscale_scale(1, 3), 3, "小于 2 的请求值都视为未指定");
    assert_eq!(resolve_upscale_scale(4, 2), 4, "显式指定的倍率优先");
    assert_eq!(resolve_upscale_scale(0, 9), 4, "默认倍率同样限定在 2..=4");

    let input = gray(600, 300);
    let out = upscale_tiled_with(&input, resolve_upscale_scale(0, 2), 512, 32, scale_tile(2)).unwrap();
    assert_eq!((out.width, out.height), (1200, 600), "输出宽高应是输入的 2 倍");
    assert_eq!(out.rgb.len(), 1200 * 600 * 3);

    // 模型实际倍率与声明的 2 倍不符时，一致性校验现在会生效
    let err = upscale_tiled_with(&input, resolve_upscale_scale(0, 2), 512, 32, scale_tile(3)).err().expect("实际 3 倍与声明的 2 倍不一致应报错");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("不一致"), "{err}");
}

#[test]
fn tiled_inpaint_rejects_mismatched_mask() {
    let rgb = gray(16, 16);
    let short_mask = MaskBuffer { width: 16, height: 16, data: vec![255; 255] };
    let err = run_tiled_inpaint(&rgb, &short_mask, |_, _| panic!("尺寸不匹配时不应执行推理"))
        .err()
        .expect("掩膜长度与图像不符时必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("不一致"), "{err}");

    let short_rgb = ImageBuffer { width: 16, height: 16, rgb: vec![120; 767] };
    assert!(run_tiled_inpaint(&short_rgb, &MaskBuffer { width: 16, height: 16, data: vec![255; 256] }, |_, _| panic!("不应执行推理")).is_err());

    // 尺寸匹配时照常执行
    let out = run_tiled_inpaint(&rgb, &MaskBuffer { width: 16, height: 16, data: vec![255; 256] }, |t, _| Ok(t.clone())).unwrap();
    assert_eq!((out.width, out.height), (16, 16));
}
