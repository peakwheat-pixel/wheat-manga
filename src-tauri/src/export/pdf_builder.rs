use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::RgbImage;
use lopdf::content::Content;
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use uuid::Uuid;

use crate::db::repo_regions::list_page_regions;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::safe_replace_file;

pub struct PdfPageSource {
    pub page_id: String,
    pub width: u32,
    pub height: u32,
    pub image_bytes: Vec<u8>,
}

struct PdfRegionText {
    bbox_x: f32,
    bbox_y: f32,
    bbox_w: f32,
    bbox_h: f32,
    font_size: Option<f32>,
    vertical: bool,
    lines: Vec<Vec<u16>>,
}

fn encode_utf16be_hex(ch: char) -> String {
    let mut units = [0_u16; 2];
    let slice = ch.encode_utf16(&mut units);
    let mut s = String::with_capacity(slice.len() * 4);
    for u in slice {
        s.push_str(&format!("{u:04X}"));
    }
    s
}

fn build_tounicode_cmap(entries: &[(u16, char)]) -> Vec<u8> {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <FFFF>\n\
         endcodespacerange\n",
    );
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for &(cid, ch) in chunk {
            out.push_str(&format!("<{cid:04X}> <{}>\n", encode_utf16be_hex(ch)));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
}

fn ensure_rgb_jpeg(bytes: &[u8]) -> AppResult<(u32, u32, Vec<u8>)> {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        if let Ok(dim) = imagesize::blob_size(bytes) {
            return Ok((dim.width as u32, dim.height as u32, bytes.to_vec()));
        }
    }
    let dyn_img = image::load_from_memory(bytes)
        .map_err(|e| AppError::Pdf(format!("解析导出图片失败: {e}")))?;
    let rgb = if dyn_img.color().has_alpha() {
        let rgba = dyn_img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        let mut flat = vec![255_u8; (w as usize) * (h as usize) * 3];
        for (i, px) in rgba.pixels().enumerate() {
            let a = px[3] as u16;
            let inv = 255 - a;
            flat[i * 3] = ((px[0] as u16 * a + 255 * inv) / 255) as u8;
            flat[i * 3 + 1] = ((px[1] as u16 * a + 255 * inv) / 255) as u8;
            flat[i * 3 + 2] = ((px[2] as u16 * a + 255 * inv) / 255) as u8;
        }
        RgbImage::from_raw(w, h, flat).ok_or_else(|| AppError::Pdf("白底合成 RGBA 失败".to_string()))?
    } else {
        dyn_img.to_rgb8()
    };
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, 92);
    rgb.write_with_encoder(encoder)
        .map_err(|e| AppError::Pdf(format!("重编码 PDF JPEG 图像失败: {e}")))?;
    Ok((w, h, out))
}

fn intern_cid(ch: char, cid_map: &mut BTreeMap<char, u16>, ordered: &mut Vec<(u16, char)>) -> Option<u16> {
    if let Some(&c) = cid_map.get(&ch) {
        return Some(c);
    }
    if ordered.len() >= 65_000 {
        return None;
    }
    let next = (ordered.len() + 1) as u16;
    cid_map.insert(ch, next);
    ordered.push((next, ch));
    Some(next)
}

fn text_lines_to_cids(
    text: &str,
    cid_map: &mut BTreeMap<char, u16>,
    ordered: &mut Vec<(u16, char)>,
) -> Vec<Vec<u16>> {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| line.chars().filter_map(|ch| intern_cid(ch, cid_map, ordered)).collect::<Vec<_>>())
        .filter(|cids| !cids.is_empty())
        .collect()
}

fn append_region_pdf_text(ops: &mut String, rt: &PdfRegionText, pw: f32, ph: f32, space_cid: u16) {
    let fs = (rt.font_size.unwrap_or_else(|| (pw.min(ph) * 0.022).max(10.0)) * 0.75).max(4.0);
    let bx = rt.bbox_x * pw;
    let by_top = rt.bbox_y * ph;
    let bw = (rt.bbox_w * pw).max(fs);
    let bh = (rt.bbox_h * ph).max(fs);
    let step = fs * 1.2;

    if rt.vertical {
        let cols = rt.lines.len().max(1) as f32;
        let col_gap = (bw / cols).max(fs * 0.9);
        for (ci, line) in rt.lines.iter().enumerate() {
            let col_x = (bx + bw - (ci as f32 + 0.5) * col_gap).clamp(0.0, pw);
            let char_step = (bh / (line.len().max(1) as f32)).min(step).max(fs * 0.8);
            for (ri, &cid) in line.iter().enumerate() {
                let py = (ph - (by_top + (ri as f32 + 0.85) * char_step)).clamp(0.0, ph);
                ops.push_str(&format!(
                    "BT\n3 Tr\n/F1 {fs:.2} Tf\n1 0 0 1 {col_x:.2} {py:.2} Tm\n<{cid:04X}> Tj\nET\n"
                ));
            }
        }
        return;
    }

    let line_count = rt.lines.len().max(1);
    let total_h = (line_count as f32) * step;
    let top_y = by_top + ((bh - total_h) * 0.5).max(0.0);
    for (li, line) in rt.lines.iter().enumerate() {
        let mut hex = String::with_capacity((line.len() + 1) * 4);
        for &cid in line {
            hex.push_str(&format!("{cid:04X}"));
        }
        if li + 1 < line_count {
            hex.push_str(&format!("{space_cid:04X}"));
        }
        let tx = bx.clamp(0.0, pw);
        let ty = (ph - (top_y + (li as f32 + 0.85) * step)).clamp(0.0, ph);
        ops.push_str(&format!(
            "BT\n3 Tr\n/F1 {fs:.2} Tf\n1 0 0 1 {tx:.2} {ty:.2} Tm\n<{hex}> Tj\nET\n"
        ));
    }
}

/// 生成双层可检索 PDF：底层为前端所见即所得光栅化成品图，上层以 `3 Tr` 透明文本保留中文检索能力
pub fn build_searchable_pdf(db: &DbManager, pages: &[PdfPageSource], output_path: &Path) -> AppResult<()> {
    if pages.is_empty() {
        return Err(AppError::Validation("导出页列表不能为空".to_string()));
    }

    let mut page_texts = Vec::with_capacity(pages.len());
    let mut cid_map: BTreeMap<char, u16> = BTreeMap::new();
    let mut cid_entries: Vec<(u16, char)> = Vec::new();
    let space_cid = intern_cid(' ', &mut cid_map, &mut cid_entries).unwrap_or(1);

    for p in pages {
        let regions = list_page_regions(db, &p.page_id)?;
        let mut items = Vec::new();
        for r in regions {
            let txt = r.translated_text.trim();
            if txt.is_empty() {
                continue;
            }
            let lines = text_lines_to_cids(txt, &mut cid_map, &mut cid_entries);
            if !lines.is_empty() {
                items.push(PdfRegionText {
                    bbox_x: r.bbox_x as f32,
                    bbox_y: r.bbox_y as f32,
                    bbox_w: r.bbox_w as f32,
                    bbox_h: r.bbox_h as f32,
                    font_size: r.font_size.map(|v| v as f32),
                    vertical: r.writing_mode == "vertical",
                    lines,
                });
            }
        }
        page_texts.push(items);
    }

    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let tounicode_id = doc.add_object(Stream::new(
        dictionary! { "Type" => "CMap" },
        build_tounicode_cmap(&cid_entries),
    ));
    let desc_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => "NM-Searchable-CJK",
        "Flags" => 4,
        "FontBBox" => vec![0.into(), (-200).into(), 1000.into(), 900.into()],
        "ItalicAngle" => 0, "Ascent" => 880, "Descent" => -120, "CapHeight" => 750, "StemV" => 80,
    });
    let cid_font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType0", "BaseFont" => "NM-Searchable-CJK",
        "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
        "FontDescriptor" => desc_id, "DW" => 1000,
    });
    let type0_font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "NM-Searchable-CJK",
        "Encoding" => "Identity-H", "DescendantFonts" => vec![cid_font_id.into()], "ToUnicode" => tounicode_id,
    });

    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(pages.len());
    for (idx, p) in pages.iter().enumerate() {
        let (img_w, img_h, jpeg_bytes) = ensure_rgb_jpeg(&p.image_bytes)?;
        let pw = (if p.width > 0 { p.width } else { img_w }) as f32 * 0.75;
        let ph = (if p.height > 0 { p.height } else { img_h }) as f32 * 0.75;

        let img_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image",
                "Width" => img_w as i64, "Height" => img_h as i64,
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode",
            },
            jpeg_bytes,
        ));

        let mut ops = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
        for rt in &page_texts[idx] {
            append_region_pdf_text(&mut ops, rt, pw, ph, space_cid);
        }
        let content_bytes = Content::decode(&ops.into_bytes())
            .and_then(|c| c.encode())
            .map_err(|e| AppError::Pdf(format!("编码 PDF 页面内容流失败: {e}")))?;
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let resources_id = doc.add_object(dictionary! {
            "XObject" => dictionary! { "Im0" => img_id },
            "Font" => dictionary! { "F1" => type0_font_id },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()],
            "Resources" => resources_id, "Contents" => content_id,
        });
        page_ids.push(page_id);
    }

    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
        "Count" => page_ids.len() as i64,
    }));
    doc.objects.insert(catalog_id, Object::Dictionary(dictionary! { "Type" => "Catalog", "Pages" => pages_id }));
    doc.trailer.set("Root", catalog_id);
    doc.compress();

    let tmp_path = output_path.with_extension(format!("pdf.tmp.{}", Uuid::new_v4()));
    if let Err(e) = doc.save(&tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::Pdf(format!("写入临时 PDF 文件失败: {e}")));
    }
    safe_replace_file(&tmp_path, output_path)?;
    Ok(())
}
