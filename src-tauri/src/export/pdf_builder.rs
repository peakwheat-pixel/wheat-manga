use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use lopdf::content::Content;
use lopdf::{dictionary, Document, Object, ObjectId, Stream};

use crate::db::repo_regions::list_page_regions;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};

pub struct PdfPageSource {
    pub page_id: String,
    pub width: u32,
    pub height: u32,
    pub image_bytes: Vec<u8>,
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
    let rgb = dyn_img.to_rgb8();
    let (w, h) = (rgb.width(), rgb.height());
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, 92);
    rgb.write_with_encoder(encoder)
        .map_err(|e| AppError::Pdf(format!("重编码 PDF JPEG 图像失败: {e}")))?;
    Ok((w, h, out))
}

fn text_to_cid_hex(text: &str, cid_map: &mut BTreeMap<char, u16>, ordered: &mut Vec<(u16, char)>) -> String {
    let mut hex = String::with_capacity(text.chars().count() * 4);
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' {
            continue;
        }
        let cid = if let Some(&c) = cid_map.get(&ch) {
            c
        } else {
            if ordered.len() >= 65_000 {
                continue;
            }
            let next = (ordered.len() + 1) as u16;
            cid_map.insert(ch, next);
            ordered.push((next, ch));
            next
        };
        hex.push_str(&format!("{cid:04X}"));
    }
    hex
}

/// 生成双层可检索 PDF：底层为前端所见即所得光栅化成品图，上层以 `3 Tr` 透明文本保留中文检索能力
pub fn build_searchable_pdf(
    db: &DbManager,
    pages: &[PdfPageSource],
    output_path: &Path,
) -> AppResult<()> {
    if pages.is_empty() {
        return Err(AppError::Validation("导出页列表不能为空".to_string()));
    }

    let mut page_texts = Vec::with_capacity(pages.len());
    let mut cid_map: BTreeMap<char, u16> = BTreeMap::new();
    let mut cid_entries: Vec<(u16, char)> = Vec::new();

    for p in pages {
        let regions = list_page_regions(db, &p.page_id)?;
        let mut items = Vec::new();
        for r in regions {
            let txt = r.translated_text.trim();
            if txt.is_empty() {
                continue;
            }
            let hex = text_to_cid_hex(txt, &mut cid_map, &mut cid_entries);
            if !hex.is_empty() {
                items.push((r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32, r.font_size.map(|v| v as f32), hex));
            }
        }
        page_texts.push(items);
    }

    if cid_entries.is_empty() {
        cid_map.insert(' ', 1);
        cid_entries.push((1, ' '));
    }

    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let tounicode_id = doc.add_object(Stream::new(dictionary! {}, build_tounicode_cmap(&cid_entries)));
    let desc_id = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => "NM-Searchable-CJK",
        "Flags" => 4,
        "FontBBox" => vec![0.into(), (-200).into(), 1000.into(), 900.into()],
        "ItalicAngle" => 0,
        "Ascent" => 880,
        "Descent" => -120,
        "CapHeight" => 750,
        "StemV" => 80,
    });
    let cid_font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType0",
        "BaseFont" => "NM-Searchable-CJK",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => desc_id,
        "DW" => 1000,
    });
    let type0_font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => "NM-Searchable-CJK",
        "Encoding" => "Identity-H",
        "DescendantFonts" => vec![cid_font_id.into()],
        "ToUnicode" => tounicode_id,
    });

    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(pages.len());
    for (idx, p) in pages.iter().enumerate() {
        let (img_w, img_h, jpeg_bytes) = ensure_rgb_jpeg(&p.image_bytes)?;
        let pw = (if p.width > 0 { p.width } else { img_w }) as f32 * 0.75;
        let ph = (if p.height > 0 { p.height } else { img_h }) as f32 * 0.75;

        let img_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => img_w as i64,
                "Height" => img_h as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            jpeg_bytes,
        ));

        let mut ops = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
        for &(bx, by, bw, bh, fs_opt, ref hex) in &page_texts[idx] {
            let fs = fs_opt.unwrap_or_else(|| (pw.min(ph) * 0.022).max(10.0)) * 0.75;
            let tx = (bx * pw).clamp(0.0, pw);
            let ty = ((1.0 - (by + bh * 0.5)) * ph).clamp(0.0, ph);
            let _ = (bw, bh);
            ops.push_str(&format!(
                "BT\n3 Tr\n/F1 {fs:.2} Tf\n1 0 0 1 {tx:.2} {ty:.2} Tm\n<{hex}> Tj\nET\n"
            ));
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
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        page_ids.push(page_id);
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => page_ids.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
            "Count" => page_ids.len() as i64,
        }),
    );
    doc.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        }),
    );
    doc.trailer.set("Root", catalog_id);
    doc.compress();

    let tmp_path = output_path.with_extension("pdf.tmp");
    doc.save(&tmp_path)
        .map_err(|e| AppError::Pdf(format!("写入临时 PDF 文件失败: {e}")))?;
    if output_path.exists() {
        let _ = fs::remove_file(output_path);
    }
    fs::rename(&tmp_path, output_path)?;
    Ok(())
}
