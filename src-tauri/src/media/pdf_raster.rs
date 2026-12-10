use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbImage};
use lopdf::xobject::PdfImage;
use lopdf::{Document, Object, ObjectId};

use crate::error::{AppError, AppResult};
use crate::media::image_limits::decode_bounded;
use crate::media::pdf_budget::check_stream_budget;
use crate::media::pdf_geometry::{inherited_xobject_dict, verify_page_is_single_full_page_image};

/// 页面显示旋转角（沿 Parent 链继承），取值 0..360
pub fn page_rotation_deg(doc: &Document, page_id: ObjectId) -> i64 {
    let mut cur_id = Some(page_id);
    for _ in 0..16 {
        let Some(id) = cur_id else { break };
        let Ok(dict) = doc.get_dictionary(id) else { break };
        if let Ok(r) = dict.get_deref(b"Rotate", doc).and_then(|o| o.as_i64()) {
            return r.rem_euclid(360);
        }
        cur_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    0
}

pub fn mime_from_magic(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

fn apply_rotation(img: DynamicImage, rot_deg: i64) -> DynamicImage {
    match rot_deg.rem_euclid(360) {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    }
}

fn encode_png(img: &DynamicImage) -> AppResult<(Vec<u8>, &'static str, u32, u32)> {
    let rgb = img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    rgb.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| AppError::Pdf(format!("编码 PDF 页面为 PNG 失败: {e}")))?;
    Ok((out, "image/png", w, h))
}

fn decode_raw_pixel_stream(
    raw: &[u8],
    w: u32,
    h: u32,
    color_space: Option<&str>,
    bpc: i64,
    page_num: u32,
) -> AppResult<DynamicImage> {
    if bpc != 8 || w == 0 || h == 0 {
        return Err(AppError::Pdf(format!(
            "PDF 第 {page_num} 页图像位深 ({bpc}) 或尺寸 ({w}x{h}) 暂不支持直接解码，请转为图片或 CBZ 后导入"
        )));
    }
    let px_count = (w as usize).saturating_mul(h as usize);
    let cs = color_space.unwrap_or("DeviceRGB");
    let rgb = match cs {
        "DeviceGray" => {
            if raw.len() < px_count {
                return Err(AppError::Pdf(format!("PDF 第 {page_num} 页灰度图像流长度不足")));
            }
            let mut buf = Vec::with_capacity(px_count * 3);
            for &g in &raw[..px_count] {
                buf.extend_from_slice(&[g, g, g]);
            }
            RgbImage::from_raw(w, h, buf)
        }
        "DeviceCMYK" => {
            if raw.len() < px_count * 4 {
                return Err(AppError::Pdf(format!("PDF 第 {page_num} 页 CMYK 图像流长度不足")));
            }
            let mut buf = Vec::with_capacity(px_count * 3);
            for chunk in raw[..px_count * 4].chunks_exact(4) {
                let (c, m, y, k) = (chunk[0] as f32 / 255.0, chunk[1] as f32 / 255.0, chunk[2] as f32 / 255.0, chunk[3] as f32 / 255.0);
                buf.push(((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8);
                buf.push(((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8);
                buf.push(((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8);
            }
            RgbImage::from_raw(w, h, buf)
        }
        "DeviceRGB" => {
            if raw.len() < px_count * 3 {
                return Err(AppError::Pdf(format!(
                    "PDF 第 {page_num} 页图像流 ({cs}) 长度不足或为不支持的压缩格式，请转为图片或 CBZ 后导入"
                )));
            }
            RgbImage::from_raw(w, h, raw[..px_count * 3].to_vec())
        }
        _ => return Err(AppError::Validation("不支持直接抽取该 PDF 色彩空间".into())),
    }
    .ok_or_else(|| AppError::Pdf(format!("构建 PDF 第 {page_num} 页 RGB 图像失败")))?;
    Ok(DynamicImage::ImageRgb8(rgb))
}

/// 页面生效的图像 XObject 列表。lopdf 自带的 `get_page_images` 只读页面自身的 Resources，
/// 而 PDF 允许把 Resources 挂在 Parent 节点上由页面继承
fn page_images(doc: &Document, page_id: ObjectId, page_num: u32) -> AppResult<Vec<PdfImage<'_>>> {
    let pdf_err = |e: lopdf::Error| AppError::Pdf(format!("解析 PDF 第 {page_num} 页图像对象失败: {e}"));
    let mut images = Vec::new();
    if let Some(xobjects) = inherited_xobject_dict(doc, page_id) {
        for (_, value) in xobjects.iter() {
            let id = value.as_reference().map_err(pdf_err)?;
            let stream = doc.get_object(id).map_err(pdf_err)?.as_stream().map_err(pdf_err)?;
            let dict = &stream.dict;
            if dict.get(b"Subtype").map_err(pdf_err)?.as_name().map_err(pdf_err)? != b"Image" {
                continue;
            }
            for key in ["Decode", "SMask", "Mask", "ImageMask", "OC", "Alternates", "SMaskInData"] {
                if dict.has(key.as_bytes()) {
                    return Err(AppError::Validation(format!("PDF 第 {page_num} 页包含暂不支持的图像属性 /{key}，请先转为图片")));
                }
            }
            images.push(PdfImage {
                id,
                width: dict.get(b"Width").map_err(pdf_err)?.as_i64().map_err(pdf_err)?,
                height: dict.get(b"Height").map_err(pdf_err)?.as_i64().map_err(pdf_err)?,
                color_space: match dict.get(b"ColorSpace") {
                    Ok(Object::Array(items)) => Some(String::from_utf8_lossy(items.first().ok_or_else(|| AppError::Validation("PDF 色彩空间为空".into()))?.as_name().map_err(pdf_err)?).to_string()),
                    Ok(Object::Name(name)) => Some(String::from_utf8_lossy(name).to_string()),
                    _ => None,
                },
                filters: match dict.get(b"Filter") {
                    Ok(Object::Array(items)) => Some(
                        items.iter().map(|o| Ok(String::from_utf8_lossy(o.as_name().map_err(pdf_err)?).to_string())).collect::<AppResult<Vec<_>>>()?,
                    ),
                    Ok(Object::Name(name)) => Some(vec![String::from_utf8_lossy(name).to_string()]),
                    _ => None,
                },
                bits_per_component: dict.get(b"BitsPerComponent").ok().map(|o| o.as_i64().map_err(pdf_err)).transpose()?,
                content: &stream.content,
                origin_dict: dict,
            });
        }
    }
    Ok(images)
}

/// 抽取单页 PDF 完整位图。前提是「页面唯一图像以整页范围绘出、无其它可见合成」可被证明，
/// 否则一律拒绝；通过后完整解码校验嵌入图像并旋正
pub fn extract_pdf_page_raster(
    doc: &Document,
    page_id: ObjectId,
    page_num: u32,
) -> AppResult<(Vec<u8>, &'static str, u32, u32)> {
    let images = page_images(doc, page_id, page_num)?;
    if images.is_empty() {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页为纯矢量/文本页且不含整页位图，单进程模式暂不支持渲染矢量 PDF，请转为图片或 CBZ 后导入"
        )));
    }
    if images.len() > 1 {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页包含 {} 个合成图像对象，无法无损单图抽取，请转为图片或 CBZ 后导入",
            images.len()
        )));
    }
    let img = &images[0];
    if img.width <= 0 || img.height <= 0 || img.width.saturating_mul(img.height) > 128_000_000 {
        return Err(AppError::Validation("PDF 位图尺寸无效或超过解码上限".into()));
    }
    let draw_rotation = verify_page_is_single_full_page_image(doc, page_id, page_num, img.id, (img.width, img.height))?;

    // /Rotate 是页面显示时的顺时针角度，内容流绘制旋转是逆时针角度；两者折算为对原始像素的顺时针旋转总量
    let rot = (page_rotation_deg(doc, page_id) + 360 - draw_rotation).rem_euclid(360);
    if rot % 90 != 0 {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页旋转角度（{rot}°）不是 90° 的整数倍，无法无损单图抽取，请转为图片或 CBZ 后导入"
        )));
    }
    if let Some(mime) = mime_from_magic(img.content) {
        let decoded = decode_bounded(img.content)
            .map_err(|e| AppError::Pdf(format!("解码校验 PDF 第 {page_num} 页图像失败: {e}")))?;
        if i64::from(decoded.width()) != img.width || i64::from(decoded.height()) != img.height {
            return Err(AppError::Validation("PDF 声明尺寸与实际位图不一致".into()));
        }
        if rot == 0 {
            return Ok((img.content.to_vec(), mime, decoded.width(), decoded.height()));
        }
        return encode_png(&apply_rotation(decoded, rot));
    }

    let stream = doc
        .get_object(img.id)
        .and_then(|o| o.as_stream())
        .map_err(|e| AppError::Pdf(format!("读取 PDF 第 {page_num} 页图像流失败: {e}")))?;
    let raw = if stream.dict.get(b"Filter").is_ok() {
        // lopdf 是完整解压后才返回，必须在解压前按声明值把疑似解压炸弹挡掉
        check_stream_budget(
            page_num,
            img.width,
            img.height,
            img.bits_per_component.unwrap_or(8),
            img.color_space.as_deref(),
            stream.content.len(),
        )?;
        let mut temp_dict = stream.dict.clone();
        temp_dict.remove(b"Subtype");
        lopdf::Stream::new(temp_dict, stream.content.clone())
            .decompressed_content()
            .map_err(|e| {
                AppError::Pdf(format!(
                    "PDF 第 {page_num} 页图像流解压失败 ({:?}): {e}，请转为图片或 CBZ 后导入",
                    img.filters
                ))
            })?
    } else {
        stream.content.clone()
    };
    let bpc = img.bits_per_component.unwrap_or(8);
    let dyn_img = decode_raw_pixel_stream(
        &raw,
        img.width.max(0) as u32,
        img.height.max(0) as u32,
        img.color_space.as_deref(),
        bpc,
        page_num,
    )?;
    encode_png(&apply_rotation(dyn_img, rot))
}
