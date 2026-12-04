use tauri::http::{header, Request, Response, StatusCode};
use tauri::Manager;

use crate::media::fonts::read_custom_font_bytes;
use crate::media::reader::{query_book_cover_page_id, read_clean_or_raw, read_page_raw, MediaPayload};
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
/// - nm://localhost/book/{book_id}/cover
/// - nm://localhost/font/{filename}
pub fn handle_nm_protocol(
    ctx: tauri::UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let state = ctx.app_handle().state::<AppState>();
    let path = request.uri().path().trim_matches('/');
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    let (cache_ctl, result) = match segments.as_slice() {
        ["page", page_id, "raw"] => ("no-cache", read_page_raw(&state.db, page_id)),
        ["page", page_id, "clean"] => ("no-cache", read_clean_or_raw(&state.db, page_id)),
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

    match result {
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
            .body(err.to_string().into_bytes())
            .unwrap_or_else(|_| Response::new(Vec::new())),
    }
}
