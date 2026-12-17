//! JPEG XL (`.jxl`) 编解码、尺寸探测与 WebView2 渲染兼容转码
//! - 编码：`jpegxl-rs` 静态链接官方 `libjxl 0.13.0`（满血 VarDCT 有损 `d=1.0, e=5` / Modular 无损 `e=3`，自动分流黑白单通道）
//! - 解码：`jxl-oxide`（纯 Rust 全解码，带 128MP 头部尺寸上限预检）

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageEncoder};
use jpegxl_rs::encode::{ColorEncoding, EncoderFrame, EncoderSpeed};
use jpegxl_rs::encoder_builder;
use jxl_oxide::integration::JxlDecoder;
use jxl_oxide::JxlImage;

use crate::error::{AppError, AppResult};
use crate::media::image_limits::MAX_DECODE_PIXELS;

const JXL_CONTAINER_SIG: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];
const JXL_HEADER_READ_LIMIT: u64 = 64 * 1024;
/// 实测黄金漫画页最优平衡点：有损 VarDCT d=1.0 Wombat(e=5)；无损 Modular Falcon(e=3)
const JXL_LOSSY_DISTANCE: f32 = 1.0;

/// 快速检测原始字节是否为 JPEG XL 裸码流（`FF 0A`）或 ISOBMFF 容器
pub(crate) fn is_jxl_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0x0A]) || bytes.starts_with(&JXL_CONTAINER_SIG)
}

/// 仅解析头部尺寸，不解码像素缓冲
pub(crate) fn probe_jxl_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !is_jxl_bytes(bytes) {
        return None;
    }
    if let Ok(dim) = imagesize::blob_size(bytes) {
        if dim.width > 0 && dim.height > 0 {
            return Some((dim.width as u32, dim.height as u32));
        }
    }
    let img = JxlImage::builder().read(Cursor::new(bytes)).ok()?;
    let hdr = img.image_header();
    if hdr.size.width > 0 && hdr.size.height > 0 {
        Some((hdr.size.width, hdr.size.height))
    } else {
        None
    }
}

/// 读取文件前 64KB 探测 JXL 尺寸（供文件夹与零散图片导入兜底）
pub(crate) fn probe_jxl_file(path: &Path) -> Option<(i64, i64)> {
    let file = File::open(path).ok()?;
    let mut head = Vec::with_capacity(4096);
    file.take(JXL_HEADER_READ_LIMIT).read_to_end(&mut head).ok()?;
    let (w, h) = probe_jxl_dimensions(&head)?;
    Some((w as i64, h as i64))
}

/// 带像素上限预检的 JXL 解码，返回标准 `DynamicImage`
pub(crate) fn decode_jxl_bounded(bytes: &[u8], max_pixels: u64) -> AppResult<DynamicImage> {
    let (w, h) = probe_jxl_dimensions(bytes)
        .ok_or_else(|| AppError::Validation("无法读取 JPEG XL 图片尺寸".into()))?;
    if w == 0 || h == 0 || (w as u64).saturating_mul(h as u64) > max_pixels {
        return Err(AppError::Validation("JPEG XL 位图尺寸无效或超过解码上限".into()));
    }
    let decoder = JxlDecoder::new(Cursor::new(bytes))
        .map_err(|e| AppError::Validation(format!("解析 JPEG XL 头失败: {e}")))?;
    DynamicImage::from_decoder(decoder)
        .map_err(|e| AppError::Validation(format!("JPEG XL 解码失败: {e}")))
}

/// 将 JXL 实时无损转码为快速 PNG，确保任意版本 Windows WebView2 均能 100% 渲染预览与画布导出
pub(crate) fn transcode_jxl_for_webview(bytes: &[u8]) -> AppResult<Vec<u8>> {
    let img = decode_jxl_bounded(bytes, MAX_DECODE_PIXELS)?;
    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        encoder
            .write_image(rgba.as_raw(), rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8)
            .map_err(|e| AppError::Validation(format!("JXL 预览转码 PNG 失败: {e}")))?;
    } else {
        let rgb = img.to_rgb8();
        encoder
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
            .map_err(|e| AppError::Validation(format!("JXL 预览转码 PNG 失败: {e}")))?;
    }
    Ok(out)
}

fn validate_dims(width: u32, height: u32, channels: usize, len: usize) -> AppResult<()> {
    if width == 0 || height == 0 {
        return Err(AppError::Validation("JPEG XL 图像尺寸无效".into()));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels))
        .ok_or_else(|| AppError::Validation("JPEG XL 图像尺寸溢出".into()))?;
    if len != expected {
        return Err(AppError::Validation("JPEG XL 像素缓冲长度与尺寸不匹配".into()));
    }
    Ok(())
}

fn encode_frame_libjxl(
    pixels: &[u8],
    width: u32,
    height: u32,
    channels: u32,
    color_encoding: ColorEncoding,
    has_alpha: bool,
    lossless: bool,
) -> AppResult<Vec<u8>> {
    let mut encoder = encoder_builder()
        .lossless(lossless)
        .uses_original_profile(lossless)
        .quality(if lossless { 0.0 } else { JXL_LOSSY_DISTANCE })
        .speed(if lossless { EncoderSpeed::Falcon } else { EncoderSpeed::Wombat })
        .has_alpha(has_alpha)
        .color_encoding(color_encoding)
        .build()
        .map_err(|e| AppError::Validation(format!("初始化 libjxl 编码器失败: {e}")))?;
    let frame = EncoderFrame::new(pixels).num_channels(channels);
    encoder
        .encode_frame(&frame, width, height)
        .map_err(|e| AppError::Validation(format!("编码 JPEG XL 失败: {e}")))
}

/// 将 RGBA8 原始像素编码为 JPEG XL（有损 VarDCT / 无损 Modular，自动识别黑白灰阶与透明通道）
pub(crate) fn encode_jxl_from_rgba(rgba: &[u8], width: u32, height: u32, lossless: bool) -> AppResult<Vec<u8>> {
    validate_dims(width, height, 4, rgba.len())?;
    let mut gray = true;
    let mut has_alpha = false;
    for px in rgba.chunks_exact(4) {
        if px[0] != px[1] || px[1] != px[2] {
            gray = false;
        }
        if px[3] != 255 {
            has_alpha = true;
        }
        if !gray && has_alpha {
            break;
        }
    }
    if !has_alpha && gray {
        let luma: Vec<u8> = rgba.chunks_exact(4).map(|px| px[0]).collect();
        return encode_frame_libjxl(&luma, width, height, 1, ColorEncoding::SrgbLuma, false, lossless);
    }
    if !has_alpha {
        let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
        for px in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&px[0..3]);
        }
        return encode_frame_libjxl(&rgb, width, height, 3, ColorEncoding::Srgb, false, lossless);
    }
    encode_frame_libjxl(rgba, width, height, 4, ColorEncoding::Srgb, true, lossless)
}

/// 将 RGB8 原始像素编码为 JPEG XL（超分输出路径共用，黑白图自动降为单通道 SrgbLuma）
pub(crate) fn encode_jxl_from_rgb(rgb: &[u8], width: u32, height: u32, lossless: bool) -> AppResult<Vec<u8>> {
    validate_dims(width, height, 3, rgb.len())?;
    if rgb.chunks_exact(3).all(|px| px[0] == px[1] && px[1] == px[2]) {
        let luma: Vec<u8> = rgb.chunks_exact(3).map(|px| px[0]).collect();
        return encode_frame_libjxl(&luma, width, height, 1, ColorEncoding::SrgbLuma, false, lossless);
    }
    encode_frame_libjxl(rgb, width, height, 3, ColorEncoding::Srgb, false, lossless)
}
