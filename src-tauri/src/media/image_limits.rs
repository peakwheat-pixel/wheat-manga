//! 带资源上限的图片解码（NM-046）。image 库的便捷解码入口 `load_from_memory` 不限宽高，
//! 不经过导入预检的入口（缩略图源图、PDF 内嵌位图）必须走这里

use std::io::Cursor;

use image::DynamicImage;

use crate::error::{AppError, AppResult};

/// 与导入通道的 128MP 预检一致
pub(crate) const MAX_DECODE_PIXELS: u64 = 128_000_000;

/// 先按文件头声明的尺寸做 128MP 预检，再让 image 库按同一上限限制实际分配
pub(crate) fn decode_bounded(bytes: &[u8]) -> AppResult<DynamicImage> {
    if crate::media::jxl_codec::is_jxl_bytes(bytes) {
        return crate::media::jxl_codec::decode_jxl_bounded(bytes, MAX_DECODE_PIXELS);
    }
    let format = image::guess_format(bytes).map_err(|_| AppError::Validation("无法识别图片格式".into()))?;
    let size = imagesize::blob_size(bytes).map_err(|_| AppError::Validation("无法读取图片尺寸".into()))?;
    if size.width == 0 || size.height == 0 || (size.width as u64).saturating_mul(size.height as u64) > MAX_DECODE_PIXELS {
        return Err(AppError::Validation("位图尺寸无效或超过解码上限".into()));
    }
    // Limits 是 non_exhaustive 结构体，只能先取默认值再逐个字段改
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(size.width as u32);
    limits.max_image_height = Some(size.height as u32);
    // RGBA8 每像素 4 字节
    limits.max_alloc = Some(MAX_DECODE_PIXELS * 4);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    reader.decode().map_err(|e| AppError::Validation(format!("图片解码失败: {e}")))
}
