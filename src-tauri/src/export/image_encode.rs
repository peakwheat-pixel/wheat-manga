//! 导出页面图像解码、RGBA8 直通快路径与多格式编码（WebP 有损/无损、JPEG、PNG）

use std::io::Cursor;
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage, RgbaImage};
use webp::Encoder as WebpEncoder;

use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::error::{AppError, AppResult};

/// 前端经 Raw IPC 上传的导出图像载荷类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPixelFormat {
    /// 已在前端 Canvas 编码好的图片字节（PNG / JPEG / WebP）
    Encoded,
    /// 未压缩的原始 RGBA8 像素（`width * height * 4` 字节），用于跳过前端 PNG 编解码
    Rgba8,
}

impl InputPixelFormat {
    pub fn parse_header(raw: Option<&str>) -> AppResult<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("encoded") => Ok(Self::Encoded),
            Some("rgba8") => Ok(Self::Rgba8),
            Some(other) => Err(AppError::Validation(format!("不支持的导出像素格式: {other}"))),
        }
    }
}

pub(crate) fn image_file_ext(image_format: &str) -> &'static str {
    match image_format {
        "jpeg" => "jpg",
        "webp" | "webp_lossless" => "webp",
        "jxl" | "jxl_lossless" => "jxl",
        _ => "png",
    }
}

fn rgba_to_rgb_on_white(rgba: &[u8]) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u16;
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else {
            let inv = 255 - a;
            rgb.push(((px[0] as u16 * a + 255 * inv) / 255) as u8);
            rgb.push(((px[1] as u16 * a + 255 * inv) / 255) as u8);
            rgb.push(((px[2] as u16 * a + 255 * inv) / 255) as u8);
        }
    }
    rgb
}

fn validate_rgba_len(bytes: &[u8], width: u32, height: u32) -> AppResult<()> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| AppError::Validation("导出图像尺寸溢出".to_string()))?;
    if expected == 0 || bytes.len() != expected {
        return Err(AppError::Validation(format!(
            "RGBA8 导出像素长度与尺寸不匹配（期望 {expected} 字节，实际 {} 字节）",
            bytes.len()
        )));
    }
    Ok(())
}

const WEBP_MAX_DIMENSION: u32 = 16_383;

fn check_webp_dims(width: u32, height: u32) -> AppResult<()> {
    if width == 0 || height == 0 || width > WEBP_MAX_DIMENSION || height > WEBP_MAX_DIMENSION {
        return Err(AppError::Validation(format!(
            "图像尺寸 {width}x{height} 超出 WebP 格式 16383px 单边上限，请改用 PNG 或 JPEG 导出"
        )));
    }
    Ok(())
}

/// 将 RGB 缓冲编码为目标格式（超分输出及白底合成场景共用）
pub(crate) fn encode_rgb_bytes(buf: &ImageBuffer, fmt: &str) -> AppResult<Vec<u8>> {
    match fmt {
        "jpeg" => {
            let rgb = RgbImage::from_raw(buf.width, buf.height, buf.rgb.clone())
                .ok_or_else(|| AppError::Validation("构造导出 RGB 缓冲失败".to_string()))?;
            let mut out = Vec::new();
            rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, 92))
                .map_err(|e| AppError::Validation(format!("编码导出 JPEG 失败: {e}")))?;
            Ok(out)
        }
        "webp" => {
            check_webp_dims(buf.width, buf.height)?;
            let mem = WebpEncoder::from_rgb(&buf.rgb, buf.width, buf.height).encode(90.0);
            Ok(mem.to_vec())
        }
        "webp_lossless" => {
            check_webp_dims(buf.width, buf.height)?;
            let mem = WebpEncoder::from_rgb(&buf.rgb, buf.width, buf.height).encode_lossless();
            Ok(mem.to_vec())
        }
        "jxl" => crate::media::jxl_codec::encode_jxl_from_rgb(&buf.rgb, buf.width, buf.height, false),
        "jxl_lossless" => crate::media::jxl_codec::encode_jxl_from_rgb(&buf.rgb, buf.width, buf.height, true),
        _ => {
            let rgb = RgbImage::from_raw(buf.width, buf.height, buf.rgb.clone())
                .ok_or_else(|| AppError::Validation("构造导出 RGB 缓冲失败".to_string()))?;
            let mut out = Vec::new();
            rgb.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .map_err(|e| AppError::Validation(format!("编码导出 PNG 失败: {e}")))?;
            Ok(out)
        }
    }
}

fn encode_rgba_bytes(rgba: &[u8], width: u32, height: u32, fmt: &str) -> AppResult<Vec<u8>> {
    match fmt {
        "webp_lossless" => {
            check_webp_dims(width, height)?;
            let mem = WebpEncoder::from_rgba(rgba, width, height).encode_lossless();
            Ok(mem.to_vec())
        }
        "webp" => {
            check_webp_dims(width, height)?;
            let mem = WebpEncoder::from_rgba(rgba, width, height).encode(90.0);
            Ok(mem.to_vec())
        }
        "jxl" => crate::media::jxl_codec::encode_jxl_from_rgba(rgba, width, height, false),
        "jxl_lossless" => crate::media::jxl_codec::encode_jxl_from_rgba(rgba, width, height, true),
        "jpeg" => {
            let buf = ImageBuffer { width, height, rgb: rgba_to_rgb_on_white(rgba) };
            encode_rgb_bytes(&buf, "jpeg")
        }
        _ => {
            let img = RgbaImage::from_raw(width, height, rgba.to_vec())
                .ok_or_else(|| AppError::Validation("构造导出 RGBA 缓冲失败".to_string()))?;
            let mut out = Vec::new();
            img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
                .map_err(|e| AppError::Validation(format!("编码导出 PNG 失败: {e}")))?;
            Ok(out)
        }
    }
}

/// 统一处理单页上传字节：支持超分、RGBA8 零 PNG 往返快路径，以及已编码字节直通
pub(crate) fn prepare_export_page_bytes(
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    pixel_format: InputPixelFormat,
    img_format: &str,
    upscaler: Option<Arc<dyn UpscaleEngine>>,
) -> AppResult<Vec<u8>> {
    if let Some(up) = upscaler {
        let buf = match pixel_format {
            InputPixelFormat::Rgba8 => {
                validate_rgba_len(&bytes, width, height)?;
                ImageBuffer { width, height, rgb: rgba_to_rgb_on_white(&bytes) }
            }
            InputPixelFormat::Encoded => {
                let dyn_img = crate::media::image_limits::decode_bounded(&bytes)
                    .map_err(|e| AppError::Validation(format!("解码待超分导出页失败: {e}")))?;
                let rgb = dyn_img.to_rgb8();
                ImageBuffer { width: rgb.width(), height: rgb.height(), rgb: rgb.into_raw() }
            }
        };
        let out_buf = up.upscale(&buf, 0)?;
        return encode_rgb_bytes(&out_buf, img_format);
    }

    match pixel_format {
        InputPixelFormat::Rgba8 => {
            validate_rgba_len(&bytes, width, height)?;
            encode_rgba_bytes(&bytes, width, height, img_format)
        }
        InputPixelFormat::Encoded if matches!(img_format, "webp_lossless" | "jxl" | "jxl_lossless") => {
            let dyn_img = crate::media::image_limits::decode_bounded(&bytes)
                .map_err(|e| AppError::Validation(format!("解码待转码导出页失败: {e}")))?;
            let rgba = dyn_img.to_rgba8();
            encode_rgba_bytes(rgba.as_raw(), rgba.width(), rgba.height(), img_format)
        }
        InputPixelFormat::Encoded => Ok(bytes),
    }
}
