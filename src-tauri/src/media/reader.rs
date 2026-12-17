use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use lopdf::Document;
use rusqlite::{params, OptionalExtension};
use zip::ZipArchive;

use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::pdf_budget::load_pdf_document;
use crate::media::pdf_raster::extract_pdf_page_raster;

const MAX_PAGE_BYTES: u64 = 128 * 1024 * 1024;
static PDF_CACHE: Mutex<Option<(String, u128, Arc<Document>)>> = Mutex::new(None);

pub(crate) fn read_bounded_bytes<R: Read>(reader: R, max_bytes: u64) -> AppResult<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(AppError::Validation(format!(
            "页面数据超出 {}MB 安全上限，已拒绝读取",
            max_bytes / (1024 * 1024)
        )));
    }
    Ok(bytes)
}

fn load_cached_pdf(pdf_path: &str) -> Option<Arc<Document>> {
    let mtime = fs::metadata(pdf_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    {
        let g = PDF_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ref p, mt, ref doc)) = *g {
            if p == pdf_path && mt == mtime {
                return Some(doc.clone());
            }
        }
    }
    let doc = Arc::new(load_pdf_document(Path::new(pdf_path)).ok()?);
    let mut g = PDF_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *g = Some((pdf_path.to_string(), mtime, doc.clone()));
    Some(doc)
}

pub struct MediaPayload {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

struct PageSourceRow {
    source_type: String,
    source_path: String,
    rel_path: String,
    clean_image_path: Option<String>,
}

fn query_page_source(db: &DbManager, page_id: &str) -> AppResult<PageSourceRow> {
    db.read(|conn| {
        conn.query_row(
            "SELECT COALESCE(c.source_type, b.source_type),
                    COALESCE(c.source_path, b.source_path),
                    p.rel_path,
                    p.clean_image_path
             FROM pages p
             JOIN books b ON b.id = p.book_id
             LEFT JOIN chapters c ON c.id = p.chapter_id
             WHERE p.id = ?1 AND p.is_trashed = 0",
            params![page_id],
            |row| {
                Ok(PageSourceRow {
                    source_type: row.get(0)?,
                    source_path: row.get(1)?,
                    rel_path: row.get(2)?,
                    clean_image_path: row.get(3)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("未找到页面: {page_id}")))
    })
}

pub fn query_book_cover_page_id(db: &DbManager, book_id: &str) -> AppResult<String> {
    db.read(|conn| {
        conn.query_row(
            "SELECT COALESCE(
                (SELECT p.id FROM books b JOIN pages p ON p.id = b.cover_page_id AND p.book_id = b.id
                 WHERE b.id = ?1 AND p.is_trashed = 0),
                (SELECT id FROM pages WHERE book_id = ?1 AND is_trashed = 0 ORDER BY page_index ASC LIMIT 1)
             )",
            params![book_id],
            |row| row.get::<_, Option<String>>(0),
        )?
        .ok_or_else(|| AppError::NotFound(format!("未找到书籍封面: {book_id}")))
    })
}

pub(crate) fn resolve_folder_page_path(root: &Path, rel_path: &str) -> AppResult<PathBuf> {
    let rel = Path::new(rel_path);
    if rel.is_absolute()
        || rel.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(AppError::Validation("非法的相对路径".to_string()));
    }
    let canon_root = fs::canonicalize(root)?;
    let canon_full = fs::canonicalize(canon_root.join(rel))?;
    if !canon_full.starts_with(&canon_root) {
        return Err(AppError::Validation("路径越界，已拒绝读取".to_string()));
    }
    Ok(canon_full)
}

/// 读取页面原始图片二进制流（禁止裸路径，仅受控 page_id）
pub fn read_page_raw(db: &DbManager, page_id: &str) -> AppResult<MediaPayload> {
    let row = query_page_source(db, page_id)?;
    match row.source_type.as_str() {
        "folder" => {
            let full = resolve_folder_page_path(Path::new(&row.source_path), &row.rel_path)?;
            read_image(File::open(full)?)
        }
        "images" => read_image(File::open(&row.rel_path)?),
        "zip" | "cbz" => {
            // rel_path 存的是解码后的条目名，可能与 zip 库内部的 CP437 名字不同，所以统一经 find_archive_entry 取
            let mut archive = ZipArchive::new(File::open(&row.source_path)?)?;
            let entry = crate::media::import_collect::find_archive_entry(&mut archive, &row.rel_path)?;
            read_image(entry)
        }
        "pdf" => read_pdf_page_image(&row.source_path, &row.rel_path),
        other => Err(AppError::Validation(format!("未知来源类型: {other}"))),
    }
}

/// 只读擦除底图。缺失、不可读或无法识别时明确返回空结果。
pub(crate) fn read_clean(db: &DbManager, page_id: &str) -> AppResult<Option<MediaPayload>> {
    let row = query_page_source(db, page_id)?;
    let payload = row.clean_image_path.as_deref()
        .and_then(|rel| db.paths().resolve_clean_image(rel))
        .filter(|path| path.is_file())
        .and_then(|path| File::open(path).ok())
        .and_then(|file| read_image(file).ok());
    Ok(payload)
}

/// 阅读器和工作台自动回退原图。导出单独处理回退确认。
pub fn read_clean_or_raw(db: &DbManager, page_id: &str) -> AppResult<MediaPayload> {
    match read_clean(db, page_id)? {
        Some(payload) => Ok(payload),
        None => read_page_raw(db, page_id),
    }
}

/// PDF 页读取。`rel_path` 形如 `page:NN`；解析不了时明确报错，不再退回第 1 页
pub(crate) fn read_pdf_page_image(pdf_path: &str, rel_path: &str) -> AppResult<MediaPayload> {
    let page_num: u32 = rel_path
        .strip_prefix("page:")
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| {
            let shown: String = rel_path.chars().take(64).collect();
            AppError::Validation(format!("PDF 页面的页号标识无效（应为 page:NN）: {shown}"))
        })?;

    if let Some(doc) = load_cached_pdf(pdf_path) {
        if let Some(&obj_id) = doc.get_pages().get(&page_num) {
            if let Ok((bytes, mime, _, _)) = extract_pdf_page_raster(&doc, obj_id, page_num) {
                return Ok(MediaPayload { bytes, mime });
            }
        }
    }

    Ok(pdf_placeholder_svg(page_num))
}

pub(crate) fn pdf_placeholder_svg(page_num: u32) -> MediaPayload {
    // 非标准图片流（如 FlateDecode 原始像素流）或矢量文本页兜底清晰 SVG 占位
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="1130" viewBox="0 0 800 1130">
  <rect width="800" height="1130" fill="#f8fafc"/>
  <rect x="32" y="32" width="736" height="1066" fill="#ffffff" stroke="#cbd5e1" stroke-width="2"/>
  <text x="400" y="540" text-anchor="middle" font-family="sans-serif" font-size="28" fill="#0f172a">PDF 第 {page_num} 页</text>
  <text x="400" y="585" text-anchor="middle" font-family="sans-serif" font-size="16" fill="#64748b">当前页为矢量或非直接封装位图流</text>
</svg>"##
    );
    MediaPayload {
        bytes: svg.into_bytes(),
        mime: "image/svg+xml",
    }
}

fn read_image(reader: impl Read) -> AppResult<MediaPayload> {
    let bytes = read_bounded_bytes(reader, MAX_PAGE_BYTES)?;
    let invalid = || AppError::Validation("来源不是支持的位图或尺寸无效".into());
    if crate::media::jxl_codec::is_jxl_bytes(&bytes) {
        let (w, h) = crate::media::jxl_codec::probe_jxl_dimensions(&bytes).ok_or_else(invalid)?;
        if w == 0 || h == 0 || (w as u64).saturating_mul(h as u64) > 128_000_000 {
            return Err(invalid());
        }
        return Ok(MediaPayload { bytes, mime: "image/jxl" });
    }
    let format = image::guess_format(&bytes).map_err(|_| invalid())?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
        | image::ImageFormat::Bmp | image::ImageFormat::Gif | image::ImageFormat::Avif) {
        return Err(invalid());
    }
    let size = imagesize::blob_size(&bytes).map_err(|_| invalid())?;
    if size.width == 0 || size.height == 0 || size.width.saturating_mul(size.height) > 128_000_000 {
        return Err(invalid());
    }
    Ok(MediaPayload { bytes, mime: format.to_mime_type() })
}
