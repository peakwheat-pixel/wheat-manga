use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use lopdf::content::Content;
use lopdf::{dictionary, Stream};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::models_pipeline::RegionItem;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::safe_replace_file;
use crate::export::pdf_font::{
    build_cid_to_gid_map, build_minimal_ttf, build_tounicode_cmap, ensure_rgb_jpeg, PdfStreamWriter,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfTextRun {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub font_size: f32,
    pub rotation: f32,
    pub vertical: bool,
    pub step_y: f32,
}

pub struct PdfPageSource {
    pub page_id: String,
    pub width: u32,
    pub height: u32,
    pub image_path: Option<PathBuf>,
    pub image_bytes: Vec<u8>,
    pub regions: Vec<RegionItem>,
    pub text_runs: Option<Vec<PdfTextRun>>,
}

struct CompiledTextRun {
    x: f32,
    y: f32,
    font_size: f32,
    rotation: f32,
    vertical: bool,
    step_y: f32,
    cids: Vec<u16>,
}

enum CompiledPageText {
    Runs(Vec<CompiledTextRun>),
    FallbackRegions(Vec<FallbackRegion>),
}

struct FallbackRegion {
    bbox_x: f32,
    bbox_y: f32,
    bbox_w: f32,
    bbox_h: f32,
    font_size: Option<f32>,
    rotation: f32,
    vertical: bool,
    lines: Vec<Vec<u16>>,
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

fn str_to_cids(s: &str, cid_map: &mut BTreeMap<char, u16>, ordered: &mut Vec<(u16, char)>) -> Vec<u16> {
    s.chars().filter_map(|ch| intern_cid(ch, cid_map, ordered)).collect()
}

fn compress_small_stream(raw: Vec<u8>) -> (bool, Vec<u8>) {
    let mut s = Stream::new(dictionary! {}, raw.clone());
    if s.compress().is_ok() && !s.content.is_empty() && s.content.len() < raw.len() {
        (true, s.content)
    } else {
        (false, raw)
    }
}

fn append_run_ops(ops: &mut String, run: &CompiledTextRun, pw: f32, ph: f32, img_w: u32, img_h: u32) {
    if run.cids.is_empty() {
        return;
    }
    let sx = if img_w > 0 { pw / img_w as f32 } else { 0.75 };
    let sy = if img_h > 0 { ph / img_h as f32 } else { 0.75 };
    let fs = (run.font_size * sx).max(4.0);
    let rad = (-run.rotation).to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());
    let base_x = (run.x * pw).clamp(0.0, pw);
    let base_y_top = run.y * ph;

    if run.vertical {
        let step_pt = (run.step_y * sy).max(fs * 0.75);
        let top_rad = run.rotation.to_radians();
        let (t_cos, t_sin) = (top_rad.cos(), top_rad.sin());
        for (i, &cid) in run.cids.iter().enumerate() {
            let lx = -fs * 0.5;
            let ly = (i as f32) * step_pt;
            let gx = (base_x + lx * t_cos - ly * t_sin).clamp(0.0, pw);
            let gy = (ph - (base_y_top + lx * t_sin + ly * t_cos)).clamp(0.0, ph);
            ops.push_str(&format!(
                "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {gx:.2} {gy:.2} Tm\n<{cid:04X}> Tj\nET\n",
                -sin_a
            ));
        }
        return;
    }

    let mut hex = String::with_capacity(run.cids.len() * 4);
    for &cid in &run.cids {
        hex.push_str(&format!("{cid:04X}"));
    }
    let gy = (ph - base_y_top).clamp(0.0, ph);
    ops.push_str(&format!(
        "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {base_x:.2} {gy:.2} Tm\n<{hex}> Tj\nET\n",
        -sin_a
    ));
}

fn append_fallback_ops(ops: &mut String, rt: &FallbackRegion, pw: f32, ph: f32, space_cid: u16) {
    let fs = (rt.font_size.unwrap_or_else(|| (pw.min(ph) * 0.022).max(10.0)) * 0.75).max(4.0);
    let bx = rt.bbox_x * pw;
    let by_top = rt.bbox_y * ph;
    let bw = (rt.bbox_w * pw).max(fs);
    let bh = (rt.bbox_h * ph).max(fs);
    let step = fs * 1.2;
    let rad = (-rt.rotation).to_radians();
    let (cos_a, sin_a) = (rad.cos(), rad.sin());

    if rt.vertical {
        let max_chars = ((bh / step).floor() as usize).max(1);
        let wrapped_cols: Vec<&[u16]> = rt.lines.iter().flat_map(|l| l.chunks(max_chars)).collect();
        let col_gap = (bw / wrapped_cols.len().max(1) as f32).max(fs * 0.9);
        for (ci, col) in wrapped_cols.iter().enumerate() {
            let col_x = (bx + bw - (ci as f32 + 0.5) * col_gap).clamp(0.0, pw);
            let char_step = (bh / col.len().max(1) as f32).min(step).max(fs * 0.8);
            for (ri, &cid) in col.iter().enumerate() {
                let py = (ph - (by_top + (ri as f32 + 0.85) * char_step)).clamp(0.0, ph);
                ops.push_str(&format!(
                    "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {col_x:.2} {py:.2} Tm\n<{cid:04X}> Tj\nET\n",
                    -sin_a
                ));
            }
        }
        return;
    }

    let max_chars = ((bw / fs).floor() as usize).max(1);
    let wrapped_lines: Vec<&[u16]> = rt.lines.iter().flat_map(|l| l.chunks(max_chars)).collect();
    let line_count = wrapped_lines.len().max(1);
    let top_y = by_top + ((bh - line_count as f32 * step) * 0.5).max(0.0);
    for (li, line) in wrapped_lines.iter().enumerate() {
        let mut hex = String::with_capacity((line.len() + 1) * 4);
        for &cid in *line { hex.push_str(&format!("{cid:04X}")); }
        if li + 1 < line_count { hex.push_str(&format!("{space_cid:04X}")); }
        let ty = (ph - (top_y + (li as f32 + 0.85) * step)).clamp(0.0, ph);
        ops.push_str(&format!(
            "BT\n3 Tr\n/F1 {fs:.2} Tf\n{cos_a:.4} {sin_a:.4} {:.4} {cos_a:.4} {:.2} {ty:.2} Tm\n<{hex}> Tj\nET\n",
            -sin_a, bx.clamp(0.0, pw)
        ));
    }
}

/// 生成双层可检索 PDF 1.5：逐页流式直写避免整卷字节驻留内存，同源排版快照 + 合规字体 + 显式 CIDToGIDMap
pub fn build_searchable_pdf_to_file(pages: &[PdfPageSource], dest_file: &Path, include_text: bool) -> AppResult<()> {
    if pages.is_empty() {
        return Err(AppError::Validation("导出页列表不能为空".to_string()));
    }

    let mut page_texts = Vec::with_capacity(pages.len());
    let mut cid_map: BTreeMap<char, u16> = BTreeMap::new();
    let mut cid_entries: Vec<(u16, char)> = Vec::new();
    let space_cid = intern_cid(' ', &mut cid_map, &mut cid_entries).unwrap_or(1);

    for p in pages {
        if !include_text {
            page_texts.push(CompiledPageText::Runs(Vec::new()));
            continue;
        }
        if let Some(runs) = &p.text_runs {
            let compiled = runs.iter().map(|r| CompiledTextRun {
                x: r.x, y: r.y, font_size: r.font_size, rotation: r.rotation, vertical: r.vertical, step_y: r.step_y,
                cids: str_to_cids(&r.text, &mut cid_map, &mut cid_entries),
            }).collect();
            page_texts.push(CompiledPageText::Runs(compiled));
        } else {
            let mut items = Vec::new();
            for r in &p.regions {
                let txt = r.translated_text.trim();
                if txt.is_empty() { continue; }
                let lines: Vec<Vec<u16>> = txt.replace("\r\n", "\n").replace('\r', "\n").split('\n')
                    .map(|l| str_to_cids(l, &mut cid_map, &mut cid_entries)).filter(|c| !c.is_empty()).collect();
                if !lines.is_empty() {
                    items.push(FallbackRegion {
                        bbox_x: r.bbox_x as f32, bbox_y: r.bbox_y as f32, bbox_w: r.bbox_w as f32, bbox_h: r.bbox_h as f32,
                        font_size: r.font_size.map(|v| v as f32), rotation: r.rotation as f32, vertical: r.writing_mode == "vertical", lines,
                    });
                }
            }
            page_texts.push(CompiledPageText::FallbackRegions(items));
        }
    }

    let mut w = PdfStreamWriter::create(File::create(dest_file)?)?;
    let catalog_id = w.alloc_id();
    let pages_id = w.alloc_id();

    let type0_id = if include_text {
        let max_cid = cid_entries.last().map(|&(c, _)| c).unwrap_or(0);
        let ttf_raw = build_minimal_ttf(max_cid.saturating_add(1));
        let orig_ttf_len = ttf_raw.len();
        let (ttf_flate, ttf_bytes) = compress_small_stream(ttf_raw);
        let font_id = w.alloc_id();
        let ttf_hdr = if ttf_flate { format!("/Length1 {orig_ttf_len} /Filter /FlateDecode") } else { format!("/Length1 {orig_ttf_len}") };
        w.write_stream(font_id, &ttf_hdr, &ttf_bytes)?;

        let (gid_flate, gid_bytes) = compress_small_stream(build_cid_to_gid_map(max_cid));
        let cid_gid_id = w.alloc_id();
        w.write_stream(cid_gid_id, if gid_flate { "/Filter /FlateDecode" } else { "" }, &gid_bytes)?;

        let (cmap_flate, cmap_bytes) = compress_small_stream(build_tounicode_cmap(&cid_entries));
        let tounicode_id = w.alloc_id();
        w.write_stream(tounicode_id, if cmap_flate { "/Type /CMap /Filter /FlateDecode" } else { "/Type /CMap" }, &cmap_bytes)?;

        let desc_id = w.alloc_id();
        w.write_obj(desc_id, &format!("<< /Type /FontDescriptor /FontName /NM-Searchable-CJK /Flags 4 /FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 750 /StemV 80 /FontFile2 {font_id} 0 R >>"))?;
        let cid_font_id = w.alloc_id();
        w.write_obj(cid_font_id, &format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /NM-Searchable-CJK /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc_id} 0 R /DW 1000 /CIDToGIDMap {cid_gid_id} 0 R >>"))?;
        let t0_id = w.alloc_id();
        w.write_obj(t0_id, &format!("<< /Type /Font /Subtype /Type0 /BaseFont /NM-Searchable-CJK /Encoding /Identity-H /DescendantFonts [{cid_font_id} 0 R] /ToUnicode {tounicode_id} 0 R >>"))?;
        Some(t0_id)
    } else {
        None
    };

    let mut page_ids = Vec::with_capacity(pages.len());
    for (idx, p) in pages.iter().enumerate() {
        let raw_bytes = match &p.image_path {
            Some(path) => fs::read(path)?,
            None => p.image_bytes.clone(),
        };
        let (img_w, img_h, jpeg_bytes) = ensure_rgb_jpeg(&raw_bytes)?;
        drop(raw_bytes);
        let pw = (if p.width > 0 { p.width } else { img_w }) as f32 * 0.75;
        let ph = (if p.height > 0 { p.height } else { img_h }) as f32 * 0.75;

        let img_id = w.alloc_id();
        w.write_stream(img_id, &format!("/Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"), &jpeg_bytes)?;
        drop(jpeg_bytes);

        let mut ops = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
        if include_text {
            match &page_texts[idx] {
                CompiledPageText::Runs(runs) => {
                    for rt in runs { append_run_ops(&mut ops, rt, pw, ph, img_w, img_h); }
                }
                CompiledPageText::FallbackRegions(regs) => {
                    for rt in regs { append_fallback_ops(&mut ops, rt, pw, ph, space_cid); }
                }
            }
        }
        let encoded_ops = Content::decode(&ops.into_bytes()).and_then(|c| c.encode())
            .map_err(|e| AppError::Pdf(format!("编码 PDF 页面内容流失败: {e}")))?;
        let (ops_flate, ops_bytes) = compress_small_stream(encoded_ops);
        let content_id = w.alloc_id();
        w.write_stream(content_id, if ops_flate { "/Filter /FlateDecode" } else { "" }, &ops_bytes)?;

        let font_res = type0_id.map_or_else(String::new, |tid| format!(" /Font << /F1 {tid} 0 R >>"));
        let page_id = w.alloc_id();
        w.write_obj(page_id, &format!("<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >>{font_res} >> /Contents {content_id} 0 R >>"))?;
        page_ids.push(page_id);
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
