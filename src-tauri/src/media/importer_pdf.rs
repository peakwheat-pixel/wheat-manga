use std::path::Path;

use lopdf::Document;
use uuid::Uuid;

use crate::db::models::BookSummary;
use crate::db::pool::DbManager;
use crate::db::repo_books::{insert_scanned_book, NewBookInput, NewPageInput};
use crate::error::{AppError, AppResult};
use crate::media::importer::{normalize_path_str, webtoon_flag};
use crate::media::pdf_raster::extract_pdf_page_raster;

pub(crate) fn scan_pdf_source(db: &DbManager, pdf_path: &Path) -> AppResult<(String, String, Vec<NewPageInput>)> {
    db.paths().check_import_source(pdf_path)?;
    if !pdf_path.is_file() {
        return Err(AppError::Validation("所选 PDF 文件不存在".to_string()));
    }
    let doc = Document::load(pdf_path).map_err(|e| AppError::Pdf(e.to_string()))?;
    let page_map = doc.get_pages();
    if page_map.is_empty() {
        return Err(AppError::Validation("PDF 文档不包含任何页面".to_string()));
    }
    let mut keys: Vec<u32> = page_map.keys().copied().collect();
    keys.sort_unstable();
    let mut pages = Vec::with_capacity(keys.len());
    for (idx, page_num) in keys.iter().enumerate() {
        let (_bytes, _mime, rw, rh) = extract_pdf_page_raster(&doc, page_map[page_num], *page_num)?;
        let (w, h) = (rw as i64, rh as i64);
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: format!("page:{page_num}"),
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }
    let title = pdf_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名 PDF".to_string());
    Ok((title, normalize_path_str(pdf_path), pages))
}

/// 只读导入 PDF 文档（逐页校验可完整提取整页位图，拒绝纯矢量或多图合成 PDF）
pub fn import_pdf(
    db: &DbManager,
    pdf_path: &Path,
    language_hint: String,
    sfx_policy: String,
) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    let (title, source_path, pages) = scan_pdf_source(db, pdf_path)?;
    insert_scanned_book(
        db,
        NewBookInput {
            id: Uuid::new_v4().to_string(),
            title,
            source_type: "pdf".to_string(),
            source_path,
            language_hint,
            sfx_policy,
            pages,
        },
    )
}

#[cfg(test)]
pub(crate) fn pdf_page_dimensions(doc: &Document, page_id: lopdf::ObjectId) -> Option<(i64, i64)> {
    let mut cur_id = Some(page_id);
    let mut media_box = None;
    let mut rotate = None;
    for _ in 0..16 {
        let Some(id) = cur_id else { break };
        let Ok(dict) = doc.get_dictionary(id) else { break };
        if media_box.is_none() {
            if let Ok(arr) = dict.get(b"MediaBox").and_then(|o| o.as_array()) {
                if arr.len() >= 4 {
                    media_box = Some(arr.clone());
                }
            }
        }
        if rotate.is_none() {
            if let Ok(r) = dict.get(b"Rotate").and_then(|o| o.as_i64()) {
                rotate = Some(r);
            }
        }
        if media_box.is_some() && rotate.is_some() {
            break;
        }
        cur_id = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    let media_box = media_box?;
    let to_f = |obj: &lopdf::Object| -> Option<f64> {
        obj.as_float()
            .map(|v| v as f64)
            .or_else(|_| obj.as_i64().map(|v| v as f64))
            .ok()
    };
    let x0 = to_f(&media_box[0])?;
    let y0 = to_f(&media_box[1])?;
    let x1 = to_f(&media_box[2])?;
    let y1 = to_f(&media_box[3])?;
    let w = (x1 - x0).abs().round() as i64;
    let h = (y1 - y0).abs().round() as i64;
    if rotate.unwrap_or(0).rem_euclid(180) == 90 {
        Some((h, w))
    } else {
        Some((w, h))
    }
}
