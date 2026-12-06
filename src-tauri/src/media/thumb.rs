use std::fs::{self, File};
use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::ImageFormat;
use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};
use crate::media::reader::{read_bounded_bytes, read_page_raw, MediaPayload};

const THUMB_MAX_SIDE: u32 = 280;
const THUMB_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// 读取或懒生成页面 JPEG 缩略图（长边 <= 280px，缓存至 cache/thumb/{book_id}/{page_id}.jpg，原子写防并发损坏）
pub fn read_or_create_page_thumb(db: &DbManager, page_id: &str) -> AppResult<MediaPayload> {
    let book_id: String = db.read(|conn| {
        conn.query_row(
            "SELECT book_id FROM pages WHERE id = ?1 AND is_trashed = 0",
            params![page_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| AppError::NotFound(format!("未找到页面: {page_id}")))
    })?;

    let dest = db.paths().checked_thumb_target(&book_id, page_id)?;
    if dest.is_file() {
        if let Ok(file) = File::open(&dest) {
            if let Ok(bytes) = read_bounded_bytes(file, THUMB_MAX_BYTES) {
                if image::guess_format(&bytes).is_ok_and(|f| f == ImageFormat::Jpeg) {
                    return Ok(MediaPayload { bytes, mime: "image/jpeg" });
                }
            }
        }
    }

    let raw = read_page_raw(db, page_id)?;
    if raw.mime == "image/svg+xml" {
        return Ok(raw);
    }

    let decoded = image::load_from_memory(&raw.bytes)
        .map_err(|e| AppError::Validation(format!("缩略图原图解码失败: {e}")))?;
    let thumb = if decoded.width().max(decoded.height()) > THUMB_MAX_SIDE {
        decoded.thumbnail(THUMB_MAX_SIDE, THUMB_MAX_SIDE)
    } else {
        decoded
    };
    let rgb = thumb.to_rgb8();
    let (tw, th) = rgb.dimensions();
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, 82)
        .encode(rgb.as_raw(), tw, th, image::ExtendedColorType::Rgb8)
        .map_err(|e| AppError::Validation(format!("编码缩略图 JPEG 失败: {e}")))?;
    let jpg_bytes = out.into_inner();

    if let Some(parent) = dest.parent() {
        let tmp = parent.join(format!(".{page_id}.{}.tmp.jpg", Uuid::new_v4()));
        if fs::write(&tmp, &jpg_bytes).is_ok() {
            if let Err(err) = fs::rename(&tmp, &dest) {
                let _ = fs::remove_file(&tmp);
                // 并发请求同一页缩略图时若另一线程已落盘，忽略覆盖失败并直接返回内存编码结果
                if !dest.is_file() {
                    eprintln!("[thumb] 落盘缩略图失败（回退内存响应）: {err}");
                }
            }
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }

    Ok(MediaPayload {
        bytes: jpg_bytes,
        mime: "image/jpeg",
    })
}
