use tauri::http::{header, Request, Response, StatusCode};
use tauri::Manager;

use crate::media::fonts::read_custom_font_bytes;
use crate::media::reader::{query_book_cover_page_id, read_clean, read_clean_or_raw, read_page_raw, MediaPayload};
use crate::media::thumb::read_or_create_page_thumb;
use crate::state::AppState;

/// 解码单段 URI 百分比编码（支持中文自定义字体文件名），遇到非法编码或路径分隔符返回 None
fn percent_decode_segment(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out).ok()?;
    if decoded.is_empty() || decoded.contains('\0') || decoded.contains('/') || decoded.contains('\\') {
        return None;
    }
    Some(decoded)
}

/// 处理 nm:// 受控二进制图片与外置字体协议：
/// - nm://localhost/page/{page_id}/raw
/// - nm://localhost/page/{page_id}/clean?v={updated_at}
/// - nm://localhost/page/{page_id}/thumb
/// - nm://localhost/book/{book_id}/cover
/// - nm://localhost/font/{filename}
pub fn handle_nm_protocol(
    ctx: tauri::UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let state = ctx.app_handle().state::<AppState>();
    let path = request.uri().path().trim_matches('/');
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if let ["page", page_id, "clean"] = segments.as_slice() {
        if request.uri().query().is_some_and(|q| q.split('&').any(|v| v == "require_clean=1")) {
            return strict_clean_response(&state.db, page_id);
        }
    }

    let (cache_ctl, result) = match segments.as_slice() {
        ["page", page_id, "raw"] => ("no-cache", read_page_raw(&state.db, page_id)),
        ["page", page_id, "clean"] => ("no-cache", read_clean_or_raw(&state.db, page_id)),
        ["page", page_id, "thumb"] => ("public, max-age=3600", read_or_create_page_thumb(&state.db, page_id)),
        ["book", book_id, "cover"] => (
            "no-cache",
            query_book_cover_page_id(&state.db, book_id)
                .and_then(|page_id| read_page_raw(&state.db, &page_id)),
        ),
        ["font", encoded_name] => {
            let res = match percent_decode_segment(encoded_name) {
                Some(name) => read_custom_font_bytes(&state.db.paths().fonts_dir, &name)
                    .map(|(mime, bytes)| MediaPayload { mime, bytes }),
                None => Err(crate::error::AppError::Validation("非法字体 URI 编码".to_string())),
            };
            ("public, max-age=3600", res)
        }
        _ => {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(b"Invalid nm:// route".to_vec())
                .unwrap_or_else(|_| Response::new(Vec::new()));
        }
    };

    media_response(cache_ctl, result)
}

// 导出可以显式要求底图，不允许协议层自动切换为原图。浏览器仍需验证图像能完整解码。
fn strict_clean_response(db: &crate::db::DbManager, page_id: &str) -> Response<Vec<u8>> {
    match read_clean(db, page_id) {
        Ok(None) => Response::builder()
            .status(StatusCode::CONFLICT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Vec::new())
            .unwrap_or_else(|_| Response::new(Vec::new())),
        Ok(Some(payload)) => media_response("no-store", Ok(payload)),
        Err(err) => media_response("no-store", Err(err)),
    }
}

fn media_response(cache_ctl: &str, result: crate::error::AppResult<MediaPayload>) -> Response<Vec<u8>> {
    let resolved = result.and_then(|payload| {
        if payload.mime == "image/jxl" {
            let png = crate::media::jxl_codec::transcode_jxl_for_webview(&payload.bytes)?;
            Ok(MediaPayload { bytes: png, mime: "image/png" })
        } else {
            Ok(payload)
        }
    });
    match resolved {
        Ok(payload) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, payload.mime)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::CACHE_CONTROL, cache_ctl)
            .body(payload.bytes)
            .unwrap_or_else(|_| Response::new(Vec::new())),
        Err(err) => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::CACHE_CONTROL, cache_ctl)
            .body(err.to_string().into_bytes())
            .unwrap_or_else(|_| Response::new(Vec::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{repo_books::list_pages, repo_page_status::update_page_inpaint_done};
    use crate::media::importer::import_images;
    use crate::tests_final_audit::{png_bytes, tmp_fa};
    use std::fs;

    #[test]
    fn export_clean_reply_exposes_missing_and_corrupt_cache_without_raw_fallback() {
        let (root, paths, db) = tmp_fa("strict-clean-response");
        let original = root.join("raw.png");
        let raw_bytes = png_bytes(8, 8, [1, 2, 3]);
        fs::write(&original, &raw_bytes).unwrap();
        let book = import_images(&db, &[original], "ja".into(), "skip".into()).unwrap();
        let page = list_pages(&db, &book.id).unwrap().remove(0);
        assert_eq!(strict_clean_response(&db, &page.id).status(), StatusCode::CONFLICT);

        let target = paths.checked_clean_target(&book.id, &page.id).unwrap();
        let rel = format!("cache/clean/{}/{}.png", book.id, page.id);
        fs::write(&target, b"broken synthetic PNG").unwrap();
        update_page_inpaint_done(&db, page.id.clone(), rel).unwrap();
        assert!(!list_pages(&db, &book.id).unwrap()[0].clean_file_missing);
        let strict = strict_clean_response(&db, &page.id);
        assert_eq!(strict.status(), StatusCode::CONFLICT);
        assert!(strict.body().is_empty());
        assert_eq!(read_clean_or_raw(&db, &page.id).unwrap().bytes, raw_bytes);

        let clean_bytes = png_bytes(8, 8, [8, 9, 10]);
        fs::write(&target, &clean_bytes).unwrap();
        let strict = strict_clean_response(&db, &page.id);
        assert_eq!(strict.status(), StatusCode::OK);
        assert_eq!(strict.into_body(), clean_bytes);
        drop(db);
    }
}
