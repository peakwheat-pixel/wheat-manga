use tauri::http::{header, Request, Response, StatusCode};
use tauri::Manager;

use crate::media::reader::{query_book_cover_page_id, read_clean_or_raw, read_page_raw};
use crate::state::AppState;

/// 处理 nm:// 受控二进制图片协议：
/// - nm://localhost/page/{page_id}/raw
/// - nm://localhost/page/{page_id}/clean?v={updated_at}
/// - nm://localhost/book/{book_id}/cover
pub fn handle_nm_protocol(
    ctx: tauri::UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    let state = ctx.app_handle().state::<AppState>();
    let path = request.uri().path().trim_matches('/');
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    let result = match segments.as_slice() {
        ["page", page_id, "raw"] => read_page_raw(&state.db, page_id),
        ["page", page_id, "clean"] => read_clean_or_raw(&state.db, page_id),
        ["book", book_id, "cover"] => {
            query_book_cover_page_id(&state.db, book_id)
                .and_then(|page_id| read_page_raw(&state.db, &page_id))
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
            .header(header::CACHE_CONTROL, "no-cache")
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
