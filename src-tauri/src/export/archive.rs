use std::fs::{self, File};
use std::io::Cursor;
use std::path::PathBuf;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::ai::traits::ImageBuffer;
use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::export_fs::commit_export_file;
use crate::export::pdf_builder::{build_searchable_pdf_to_file, PdfPageSource, PdfTextRun};
use crate::export::session::{ExportResult, ExportSession};

pub(crate) struct StoredExportPage {
    pub(crate) page_index: usize,
    pub(crate) page_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) file_path: PathBuf,
    pub(crate) regions: Vec<RegionItem>,
    pub(crate) text_runs: Option<Vec<PdfTextRun>>,
}

pub(crate) fn encode_image_bytes(buf: &ImageBuffer, fmt: &str) -> AppResult<Vec<u8>> {
    let rgb = RgbImage::from_raw(buf.width, buf.height, buf.rgb.clone())
        .ok_or_else(|| AppError::Validation("构造超分输出 RGB 缓冲失败".to_string()))?;
    let mut out = Vec::new();
    match fmt {
        "jpeg" => rgb
            .write_with_encoder(JpegEncoder::new_with_quality(&mut out, 92))
            .map_err(|e| AppError::Validation(format!("编码超分 JPEG 失败: {e}")))?,
        "webp" => rgb
            .write_to(&mut Cursor::new(&mut out), ImageFormat::WebP)
            .map_err(|e| AppError::Validation(format!("编码超分 WebP 失败: {e}")))?,
        _ => rgb
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| AppError::Validation(format!("编码超分 PNG 失败: {e}")))?,
    }
    Ok(out)
}

pub(crate) fn finalize_inner(db: &DbManager, sess: &ExportSession) -> AppResult<ExportResult> {
    if sess.pages.is_empty() {
        return Err(AppError::Validation("导出会话内没有任何页面".to_string()));
    }
    if sess.export_format == "pdf" {
        let mut pdf_pages = Vec::with_capacity(sess.pages.len());
        for p in &sess.pages {
            pdf_pages.push(PdfPageSource {
                page_id: p.page_id.clone(),
                width: p.width,
                height: p.height,
                image_path: Some(p.file_path.clone()),
                image_bytes: Vec::new(),
                regions: p.regions.clone(),
                text_runs: p.text_runs.clone(),
            });
        }
        let tmp_pdf = sess.output_path.with_extension(format!("pdf.tmp.{}", Uuid::new_v4()));
        if let Err(err) = build_searchable_pdf_to_file(&pdf_pages, &tmp_pdf, sess.include_text) {
            let _ = fs::remove_file(&tmp_pdf);
            return Err(err);
        }
        commit_export_file(db, &tmp_pdf, &sess.output_path)?;
    } else {
        let tmp_zip = sess.output_path.with_extension(format!("zip.tmp.{}", Uuid::new_v4()));
        let write_res = (|| -> AppResult<()> {
            let file = File::create(&tmp_zip)?;
            let mut zip = ZipWriter::new(file);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (idx, p) in sess.pages.iter().enumerate() {
                let ext = p.file_path.extension().and_then(|s| s.to_str()).unwrap_or("png");
                zip.start_file(format!("{:04}.{ext}", idx + 1), opts)?;
                let mut src_file = File::open(&p.file_path)?;
                std::io::copy(&mut src_file, &mut zip)?;
            }
            zip.finish()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = fs::remove_file(&tmp_zip);
            return Err(err);
        }
        commit_export_file(db, &tmp_zip, &sess.output_path)?;
    }
    let meta = fs::metadata(&sess.output_path)?;
    Ok(ExportResult {
        output_path: sess.output_path.to_string_lossy().to_string(),
        page_count: sess.pages.len(),
        total_bytes: meta.len(),
    })
}
