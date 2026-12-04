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

const MAX_PAGE_BYTES: u64 = 128 * 1024 * 1024;
static PDF_CACHE: Mutex<Option<(String, u64, Arc<Document>)>> = Mutex::new(None);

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
        .map(|d| d.as_secs())
        .unwrap_or(0);
    {
        let g = PDF_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((ref p, mt, ref doc)) = *g {
            if p == pdf_path && mt == mtime {
                return Some(doc.clone());
            }
        }
    }
    let doc = Arc::new(Document::load(pdf_path).ok()?);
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
            "SELECT b.source_type, b.source_path, p.rel_path, p.clean_image_path
             FROM pages p
             JOIN books b ON b.id = p.book_id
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
                (SELECT p.id FROM books b JOIN pages p ON p.id = b.cover_page_id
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
            let bytes = fs::read(&full)?;
            Ok(MediaPayload {
                mime: mime_from_path(&full, &bytes),
                bytes,
            })
        }
        "images" => {
            let full = Path::new(&row.rel_path);
            let bytes = fs::read(full)?;
            Ok(MediaPayload {
                mime: mime_from_path(full, &bytes),
                bytes,
            })
        }
        "zip" | "cbz" => {
            let mut archive = ZipArchive::new(File::open(&row.source_path)?)?;
            let entry = archive.by_name(&row.rel_path)?;
            let bytes = read_bounded_bytes(entry, MAX_PAGE_BYTES)?;
            Ok(MediaPayload {
                mime: mime_from_path(Path::new(&row.rel_path), &bytes),
                bytes,
            })
        }
        "pdf" => read_pdf_page_image(&row.source_path, &row.rel_path),
        other => Err(AppError::Validation(format!("未知来源类型: {other}"))),
    }
}

/// 读取擦除后底图；若本地缓存缺失，自动优雅回退返回原图（绝不返回 404 白屏）
pub fn read_clean_or_raw(db: &DbManager, page_id: &str) -> AppResult<MediaPayload> {
    let row = query_page_source(db, page_id)?;
    if let Some(ref clean_rel) = row.clean_image_path {
        if let Some(abs_clean) = db.paths().resolve_clean_image(clean_rel) {
            if abs_clean.is_file() {
                if let Ok(bytes) = fs::read(&abs_clean) {
                    return Ok(MediaPayload {
                        mime: mime_from_path(&abs_clean, &bytes),
                        bytes,
                    });
                }
            }
        }
    }
    read_page_raw(db, page_id)
}

fn read_pdf_page_image(pdf_path: &str, rel_path: &str) -> AppResult<MediaPayload> {
    let page_num: u32 = rel_path
        .strip_prefix("page:")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    if let Some(doc) = load_cached_pdf(pdf_path) {
        if let Some(&obj_id) = doc.get_pages().get(&page_num) {
            if let Ok(images) = doc.get_page_images(obj_id) {
                for img in images {
                    let bytes = img.content.to_vec();
                    if let Some(mime) = mime_from_magic(&bytes) {
                        return Ok(MediaPayload { bytes, mime });
                    }
                }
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

fn mime_from_path(path: &Path, bytes: &[u8]) -> &'static str {
    if let Some(m) = mime_from_magic(bytes) {
        return m;
    }
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("avif") => "image/avif",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn mime_from_magic(bytes: &[u8]) -> Option<&'static str> {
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
