use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::db::repo_books::get_book_summary;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::pdf_builder::{build_searchable_pdf, PdfPageSource};

const MAX_EXPORT_PAGE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
pub struct BeginExportInput {
    pub book_id: String,
    pub export_format: String,
    pub image_format: String,
    pub output_path: String,
    pub upscale_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub output_path: String,
    pub page_count: usize,
    pub total_bytes: u64,
}

struct StoredExportPage {
    page_index: usize,
    page_id: String,
    width: u32,
    height: u32,
    file_path: PathBuf,
}

pub(crate) struct ExportSession {
    pub(crate) export_format: String,
    pub(crate) image_format: String,
    pub(crate) output_path: PathBuf,
    pub(crate) tmp_dir: PathBuf,
    pub(crate) upscale_enabled: bool,
    pages: Vec<StoredExportPage>,
}

pub struct ExportManager {
    sessions: Mutex<HashMap<String, ExportSession>>,
}

impl Default for ExportManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ExportManager {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn begin_session(&self, db: &DbManager, input: BeginExportInput) -> AppResult<String> {
        if !matches!(input.export_format.as_str(), "zip" | "pdf") {
            return Err(AppError::Validation(format!("不支持的导出格式: {}", input.export_format)));
        }
        if !matches!(input.image_format.as_str(), "png" | "jpeg" | "webp") {
            return Err(AppError::Validation(format!("不支持的导出图像编码: {}", input.image_format)));
        }
        let out_trim = input.output_path.trim();
        if out_trim.is_empty() {
            return Err(AppError::Validation("导出目标路径不能为空".to_string()));
        }
        let output_path = PathBuf::from(out_trim);
        let parent = output_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| AppError::Validation("导出路径缺少有效父目录".to_string()))?;
        if !parent.is_dir() {
            return Err(AppError::NotFound(format!("导出目标目录不存在: {}", parent.display())));
        }
        let book = get_book_summary(db, &input.book_id)?
            .ok_or_else(|| AppError::NotFound("目标书籍不存在".to_string()))?;
        if output_path == db.paths().db_file || output_path == Path::new(&book.source_path) {
            return Err(AppError::Validation("导出路径不可覆盖应用数据库或原始漫画文件".to_string()));
        }

        let sid = Uuid::new_v4().to_string();
        let tmp_dir = std::env::temp_dir().join(format!("nmv2-export-{sid}"));
        fs::create_dir_all(&tmp_dir)?;
        let session = ExportSession {
            export_format: input.export_format,
            image_format: input.image_format,
            output_path,
            tmp_dir,
            upscale_enabled: input.upscale_enabled,
            pages: Vec::new(),
        };
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).insert(sid.clone(), session);
        Ok(sid)
    }

    pub fn is_upscale_enabled(&self, session_id: &str) -> AppResult<bool> {
        let g = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let sess = g.get(session_id).ok_or_else(|| AppError::NotFound("导出会话不存在或已结束".to_string()))?;
        Ok(sess.upscale_enabled)
    }

    pub fn append_page(
        &self,
        session_id: &str,
        page_index: usize,
        page_id: String,
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        upscaler: Option<Arc<dyn UpscaleEngine>>,
    ) -> AppResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_EXPORT_PAGE_BYTES {
            return Err(AppError::Validation("单页导出图像字节长度无效或超出 64MB 上限".to_string()));
        }
        let (tmp_dir, img_format) = {
            let g = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let sess = g.get(session_id).ok_or_else(|| AppError::NotFound("导出会话不存在或已结束".to_string()))?;
            (sess.tmp_dir.clone(), sess.image_format.clone())
        };

        let (final_w, final_h, final_bytes) = if let Some(up) = upscaler {
            let dyn_img = image::load_from_memory(&bytes)
                .map_err(|e| AppError::Validation(format!("解码待超分导出页失败: {e}")))?;
            let rgb = dyn_img.to_rgb8();
            let buf = ImageBuffer { width: rgb.width(), height: rgb.height(), rgb: rgb.into_raw() };
            let out_buf = up.upscale(&buf, 2)?;
            let enc = encode_image_bytes(&out_buf, &img_format)?;
            (out_buf.width, out_buf.height, enc)
        } else {
            (width, height, bytes)
        };

        let ext = match img_format.as_str() {
            "jpeg" => "jpg",
            "webp" => "webp",
            _ => "png",
        };
        let file_path = tmp_dir.join(format!("{page_index:05}.{ext}"));
        fs::write(&file_path, &final_bytes)?;

        let mut g = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let sess = g.get_mut(session_id).ok_or_else(|| AppError::NotFound("导出会话已取消".to_string()))?;
        sess.pages.push(StoredExportPage {
            page_index,
            page_id,
            width: final_w,
            height: final_h,
            file_path,
        });
        Ok(())
    }

    pub fn finalize_session(&self, db: &DbManager, session_id: &str) -> AppResult<ExportResult> {
        let mut sess = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id)
            .ok_or_else(|| AppError::NotFound("导出会话不存在或已结束".to_string()))?;
        sess.pages.sort_by_key(|p| p.page_index);
        let res = finalize_inner(db, &sess);
        let _ = fs::remove_dir_all(&sess.tmp_dir);
        res
    }

    pub fn cancel_session(&self, session_id: &str) {
        if let Some(sess) = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session_id) {
            let _ = fs::remove_dir_all(&sess.tmp_dir);
        }
    }
}

fn encode_image_bytes(buf: &ImageBuffer, fmt: &str) -> AppResult<Vec<u8>> {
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

fn finalize_inner(db: &DbManager, sess: &ExportSession) -> AppResult<ExportResult> {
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
                image_bytes: fs::read(&p.file_path)?,
            });
        }
        build_searchable_pdf(db, &pdf_pages, &sess.output_path)?;
    } else {
        let tmp_zip = sess.output_path.with_extension("zip.tmp");
        let file = File::create(&tmp_zip)?;
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (idx, p) in sess.pages.iter().enumerate() {
            let ext = p.file_path.extension().and_then(|s| s.to_str()).unwrap_or("png");
            zip.start_file(format!("{:04}.{ext}", idx + 1), opts)?;
            zip.write_all(&fs::read(&p.file_path)?)?;
        }
        zip.finish()?;
        if sess.output_path.exists() {
            let _ = fs::remove_file(&sess.output_path);
        }
        fs::rename(&tmp_zip, &sess.output_path)?;
    }
    let meta = fs::metadata(&sess.output_path)?;
    Ok(ExportResult {
        output_path: sess.output_path.to_string_lossy().to_string(),
        page_count: sess.pages.len(),
        total_bytes: meta.len(),
    })
}
