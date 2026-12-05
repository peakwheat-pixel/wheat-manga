use std::fs::{self, File};
use std::path::{Path, PathBuf};

use lopdf::content::Content;
use uuid::Uuid;

use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::safe_replace_file;
use crate::export::pdf_font::{
    build_cid_to_gid_map, build_minimal_ttf, build_tounicode_cmap, ensure_rgb_jpeg,
};
use crate::export::pdf_text::{
    append_page_text_ops, compile_page_text, PageText, PdfTextRun, TextCatalog, PX_TO_PT,
};
use crate::export::pdf_writer::{flate_compress, PdfStreamWriter};

pub struct PdfPageSource {
    pub page_id: String,
    /// 排版快照所在的源位图尺寸：页面尺寸按它换算，与嵌入图像是否超分无关
    pub source_width: u32,
    pub source_height: u32,
    pub image_path: Option<PathBuf>,
    pub image_bytes: Vec<u8>,
    pub regions: Vec<RegionItem>,
    pub text_runs: Option<Vec<PdfTextRun>>,
}

/// 写入全卷共享的字体程序、CIDToGIDMap 与 ToUnicode，返回 Type0 字体对象 id
fn write_font_resources(w: &mut PdfStreamWriter, catalog: &TextCatalog) -> AppResult<u32> {
    let max_cid = catalog.max_cid();
    let ttf_raw = build_minimal_ttf(max_cid.saturating_add(1));
    let orig_ttf_len = ttf_raw.len();
    let (ttf_flate, ttf_bytes) = flate_compress(ttf_raw);
    let font_id = w.alloc_id();
    let ttf_hdr = if ttf_flate {
        format!("/Length1 {orig_ttf_len} /Filter /FlateDecode")
    } else {
        format!("/Length1 {orig_ttf_len}")
    };
    w.write_stream(font_id, &ttf_hdr, &ttf_bytes)?;

    let (gid_flate, gid_bytes) = flate_compress(build_cid_to_gid_map(max_cid));
    let cid_gid_id = w.alloc_id();
    w.write_stream(cid_gid_id, if gid_flate { "/Filter /FlateDecode" } else { "" }, &gid_bytes)?;

    let (cmap_flate, cmap_bytes) = flate_compress(build_tounicode_cmap(catalog.entries()));
    let tounicode_id = w.alloc_id();
    w.write_stream(tounicode_id, if cmap_flate { "/Type /CMap /Filter /FlateDecode" } else { "/Type /CMap" }, &cmap_bytes)?;

    let desc_id = w.alloc_id();
    w.write_obj(
        desc_id,
        &format!(
            "<< /Type /FontDescriptor /FontName /NM-Searchable-CJK /Flags 4 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 750 /StemV 80 /FontFile2 {font_id} 0 R >>"
        ),
    )?;
    let cid_font_id = w.alloc_id();
    w.write_obj(
        cid_font_id,
        &format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /NM-Searchable-CJK /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc_id} 0 R /DW 1000 /CIDToGIDMap {cid_gid_id} 0 R >>"
        ),
    )?;
    let type0_id = w.alloc_id();
    w.write_obj(
        type0_id,
        &format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /NM-Searchable-CJK /Encoding /Identity-H /DescendantFonts [{cid_font_id} 0 R] /ToUnicode {tounicode_id} 0 R >>"
        ),
    )?;
    Ok(type0_id)
}

/// 写入单页：整页图像（经 cm 缩放到页面框）+ 不可见文本层，返回页面对象 id
fn write_page(
    w: &mut PdfStreamWriter,
    p: &PdfPageSource,
    pages_id: u32,
    font_id: Option<u32>,
    text: Option<&PageText>,
    space_cid: u16,
) -> AppResult<u32> {
    let raw_bytes = match &p.image_path {
        Some(path) => fs::read(path)?,
        None => p.image_bytes.clone(),
    };
    let (img_w, img_h, jpeg_bytes) = ensure_rgb_jpeg(&raw_bytes)?;
    drop(raw_bytes);
    // 页面框按排版快照的源位图尺寸换算：超分只提升嵌入图像的分辨率，文本层坐标系不随倍率变化
    let (page_w_px, page_h_px) = if p.source_width > 0 && p.source_height > 0 {
        (p.source_width, p.source_height)
    } else {
        (img_w, img_h)
    };
    let pw = page_w_px as f32 * PX_TO_PT;
    let ph = page_h_px as f32 * PX_TO_PT;

    let img_id = w.alloc_id();
    w.write_stream(
        img_id,
        &format!(
            "/Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
        ),
        &jpeg_bytes,
    )?;
    drop(jpeg_bytes);

    let mut ops = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
    if let Some(text) = text {
        append_page_text_ops(&mut ops, text, pw, ph, space_cid);
    }
    let encoded_ops = Content::decode(&ops.into_bytes())
        .and_then(|c| c.encode())
        .map_err(|e| AppError::Pdf(format!("编码 PDF 页面内容流失败: {e}")))?;
    let (ops_flate, ops_bytes) = flate_compress(encoded_ops);
    let content_id = w.alloc_id();
    w.write_stream(content_id, if ops_flate { "/Filter /FlateDecode" } else { "" }, &ops_bytes)?;

    let font_res = font_id.map_or_else(String::new, |fid| format!(" /Font << /F1 {fid} 0 R >>"));
    let page_id = w.alloc_id();
    w.write_obj(
        page_id,
        &format!(
            "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >>{font_res} >> /Contents {content_id} 0 R >>"
        ),
    )?;
    Ok(page_id)
}

/// 生成双层可检索 PDF 1.5：逐页流式直写避免整卷字节驻留内存，同源排版快照 + 合规字体 + 显式 CIDToGIDMap
pub fn build_searchable_pdf_to_file(pages: &[PdfPageSource], dest_file: &Path, include_text: bool) -> AppResult<()> {
    if pages.is_empty() {
        return Err(AppError::Validation("导出页列表不能为空".to_string()));
    }
    let mut catalog = TextCatalog::new();
    let space_cid = catalog.intern(' ').unwrap_or(1);
    let page_texts: Vec<Option<PageText>> = pages
        .iter()
        .map(|p| include_text.then(|| compile_page_text(p.text_runs.as_deref(), &p.regions, &mut catalog)))
        .collect();

    if catalog.overflowed() { return Err(AppError::Validation("检索字符种类超过 65000，请分卷导出".into())); }
    let mut w = PdfStreamWriter::create(File::create(dest_file)?)?;
    let catalog_id = w.alloc_id();
    let pages_id = w.alloc_id();
    let font_id = if include_text {
        Some(write_font_resources(&mut w, &catalog)?)
    } else {
        None
    };

    let mut page_ids = Vec::with_capacity(pages.len());
    for (p, text) in pages.iter().zip(&page_texts) {
        page_ids.push(write_page(&mut w, p, pages_id, font_id, text.as_ref(), space_cid)?);
    }

    let kids: String = page_ids.iter().map(|id| format!("{id} 0 R")).collect::<Vec<_>>().join(" ");
    w.write_obj(pages_id, &format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", page_ids.len()))?;
    w.write_obj(catalog_id, &format!("<< /Type /Catalog /Pages {pages_id} 0 R >>"))?;
    w.finish(catalog_id)
}

pub fn build_searchable_pdf(pages: &[PdfPageSource], output_path: &Path, include_text: bool) -> AppResult<()> {
    let tmp_path = output_path.with_extension(format!("pdf.tmp.{}", Uuid::new_v4()));
    if let Err(e) = build_searchable_pdf_to_file(pages, &tmp_path, include_text) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    safe_replace_file(&tmp_path, output_path)
}
