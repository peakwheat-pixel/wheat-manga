use std::io::Cursor;

use image::{DynamicImage, ImageFormat, RgbImage};
use lopdf::content::Content;
use lopdf::{Document, ObjectId};

use crate::error::{AppError, AppResult};

pub fn page_rotation_deg(doc: &Document, page_id: ObjectId) -> i64 {
    let mut cur_id = Some(page_id);
    for _ in 0..16 {
        let Some(id) = cur_id else { break };
        let Ok(dict) = doc.get_dictionary(id) else { break };
        if let Ok(r) = dict.get(b"Rotate").and_then(|o| o.as_i64()) {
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

fn count_page_xobjects(doc: &Document, page_id: ObjectId) -> usize {
    let mut cur_id = Some(page_id);
    for _ in 0..16 {
        let Some(id) = cur_id else { break };
        let Ok(dict) = doc.get_dictionary(id) else { break };
        if let Ok(res_obj) = dict.get(b"Resources") {
            let res_dict = res_obj
                .as_reference()
                .ok()
                .and_then(|r| doc.get_dictionary(r).ok())
                .or_else(|| res_obj.as_dict().ok());
            if let Some(rd) = res_dict {
                if let Ok(xo) = rd.get(b"XObject") {
                    let xo_dict = xo
                        .as_reference()
                        .ok()
                        .and_then(|r| doc.get_dictionary(r).ok())
                        .or_else(|| xo.as_dict().ok());
                    if let Some(xd) = xo_dict {
                        return xd.len();
                    }
                }
            }
        }
        cur_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    0
}

fn verify_single_image_page_content(doc: &Document, page_id: ObjectId, page_num: u32) -> AppResult<()> {
    let xo_count = count_page_xobjects(doc, page_id);
    if xo_count != 1 {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页包含 {xo_count} 个 XObject 资源（仅支持单整页位图 PDF），请转为图片或 CBZ 后导入"
        )));
    }
    let raw_content = doc
        .get_page_content(page_id)
        .map_err(|e| AppError::Pdf(format!("读取 PDF 第 {page_num} 页内容流失败: {e}")))?;
    let content = Content::decode(&raw_content)
        .map_err(|e| AppError::Pdf(format!("解析 PDF 第 {page_num} 页内容流失败: {e}")))?;

    let mut do_count = 0usize;
    let mut tr_stack: Vec<i64> = vec![0];
    for op in &content.operations {
        match op.operator.as_str() {
            "q" => tr_stack.push(*tr_stack.last().unwrap_or(&0)),
            "Q" => {
                if tr_stack.len() > 1 {
                    tr_stack.pop();
                }
            }
            "BT" => {
                if let Some(top) = tr_stack.last_mut() {
                    *top = 0;
                }
            }
            "Tr" => {
                let mode = op.operands.first().and_then(|o| o.as_i64().ok()).unwrap_or(0);
                if let Some(top) = tr_stack.last_mut() {
                    *top = mode;
                }
            }
            "Do" => do_count += 1,
            "Tj" | "TJ" | "'" | "\"" => {
                if *tr_stack.last().unwrap_or(&0) != 3 {
                    return Err(AppError::Validation(format!(
                        "PDF 第 {page_num} 页包含叠加可见文字（非单图或双层不可见检索层），请转为图片或 CBZ 后导入"
                    )));
                }
            }
            "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" | "sh" | "BI" | "ID" | "EI" => {
                return Err(AppError::Validation(format!(
                    "PDF 第 {page_num} 页包含矢量绘制或内联图像合成操作（{}），请转为图片或 CBZ 后导入",
                    op.operator
                )));
            }
            _ => {}
        }
    }
    if do_count != 1 {
        return Err(AppError::Validation(format!(
            "PDF 第 {page_num} 页执行了 {do_count} 次图像绘制（Do），非单次整页位图，请转为图片或 CBZ 后导入"
        )));
    }
    Ok(())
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
        _ => {
            if raw.len() < px_count * 3 {
                return Err(AppError::Pdf(format!(
                    "PDF 第 {page_num} 页图像流 ({cs}) 长度不足或为不支持的压缩格式，请转为图片或 CBZ 后导入"
                )));
            }
            RgbImage::from_raw(w, h, raw[..px_count * 3].to_vec())
        }
    }
    .ok_or_else(|| AppError::Pdf(format!("构建 PDF 第 {page_num} 页 RGB 图像失败")))?;
    Ok(DynamicImage::ImageRgb8(rgb))
}

/// 抽取单页 PDF 完整位图（校验单次 Do + 禁止矢量/可见文字合成，并完整解码校验嵌入图像与 /Rotate）
pub fn extract_pdf_page_raster(
    doc: &Document,
    page_id: ObjectId,
    page_num: u32,
) -> AppResult<(Vec<u8>, &'static str, u32, u32)> {
    let images = doc
        .get_page_images(page_id)
        .map_err(|e| AppError::Pdf(format!("解析 PDF 第 {page_num} 页图像对象失败: {e}")))?;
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
    verify_single_image_page_content(doc, page_id, page_num)?;

    let img = &images[0];
    let rot = page_rotation_deg(doc, page_id);
    if let Some(mime) = mime_from_magic(img.content) {
        let decoded = image::load_from_memory(img.content)
            .map_err(|e| AppError::Pdf(format!("解码校验 PDF 第 {page_num} 页图像失败: {e}")))?;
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
