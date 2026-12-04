use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::db::repo_books::{get_book_summary, list_pages};
use crate::db::repo_regions::list_page_regions;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::archive::{encode_image_bytes, finalize_inner, StoredExportPage};
use crate::export::export_fs::validate_export_output_path;
use crate::export::pdf_builder::PdfTextRun;

const MAX_EXPORT_PAGE_BYTES: usize = 64 * 1024 * 1024;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct BeginExportInput {
    pub book_id: String,
    pub export_format: String,
    pub image_format: String,
    pub output_path: String,
    pub upscale_enabled: bool,
    #[serde(default = "default_true")]
    pub include_text: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub output_path: String,
    pub page_count: usize,
    pub total_bytes: u64,
}

pub(crate) struct ExportSession {
    pub(crate) book_id: String,
    pub(crate) export_format: String,
    pub(crate) image_format: String,
    pub(crate) output_path: PathBuf,
    pub(crate) tmp_dir: PathBuf,
    pub(crate) upscale_enabled: bool,
    pub(crate) include_text: bool,
    pub(crate) cancelled: bool,
    pub(crate) finalizing: bool,
    pub(crate) in_flight_appends: usize,
    pub(crate) pages: Vec<StoredExportPage>,
    pending_text: HashMap<usize, (String, Vec<PdfTextRun>)>,
}

impl Drop for ExportSession {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp_dir);
    }
}

type SessionEntry = Arc<(Mutex<ExportSession>, Condvar)>;

struct InFlightGuard<'a> {
    entry: &'a SessionEntry,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.entry.0.lock().unwrap_or_else(|e| e.into_inner());
        g.in_flight_appends = g.in_flight_appends.saturating_sub(1);
        self.entry.1.notify_all();
    }
}

pub struct ExportManager {
    sessions: Mutex<HashMap<String, SessionEntry>>,
}

impl Default for ExportManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ExportManager {
    pub fn new() -> Self {
        Self { sessions: Mutex::new(HashMap::new()) }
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
        if get_book_summary(db, &input.book_id)?.is_none() {
            return Err(AppError::NotFound("目标书籍不存在".to_string()));
        }
        let output_path = validate_export_output_path(db, PathBuf::from(out_trim).as_path())?;

        let sid = Uuid::new_v4().to_string();
        let tmp_dir = std::env::temp_dir().join(format!("nmv2-export-{sid}"));
        fs::create_dir_all(&tmp_dir)?;
        let session = ExportSession {
            book_id: input.book_id,
            export_format: input.export_format,
            image_format: input.image_format,
            output_path,
            tmp_dir,
            upscale_enabled: input.upscale_enabled,
            include_text: input.include_text,
            cancelled: false,
            finalizing: false,
            in_flight_appends: 0,
            pages: Vec::new(),
            pending_text: HashMap::new(),
        };
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sid.clone(), Arc::new((Mutex::new(session), Condvar::new())));
        Ok(sid)
    }

    pub fn is_upscale_enabled(&self, session_id: &str) -> AppResult<bool> {
        let entry = self.get_session_entry(session_id)?;
        let g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled || g.finalizing {
            return Err(AppError::NotFound("导出会话已取消或已进入封装终态".to_string()));
        }
        Ok(g.upscale_enabled)
    }

    fn get_session_entry(&self, session_id: &str) -> AppResult<SessionEntry> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound("导出会话不存在或已结束".to_string()))
    }

    pub fn set_page_text(&self, db: &DbManager, session_id: &str, page_index: usize, page_id: String, runs: Vec<PdfTextRun>) -> AppResult<()> {
        let entry = self.get_session_entry(session_id)?;
        let book_id = {
            let g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.cancelled || g.finalizing {
                return Err(AppError::NotFound("导出会话已取消或已进入封装终态".to_string()));
            }
            g.book_id.clone()
        };
        let belongs = list_pages(db, &book_id)?.iter().any(|p| p.id == page_id);
        if !belongs {
            return Err(AppError::Validation(format!("页面 `{page_id}` 不属于当前导出书籍 `{book_id}`")));
        }
        let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled || g.finalizing {
            return Err(AppError::NotFound("导出会话已取消或已进入封装终态".to_string()));
        }
        if let Some(p) = g.pages.iter_mut().find(|p| p.page_index == page_index && p.page_id == page_id) {
            p.text_runs = Some(runs);
        } else {
            g.pending_text.insert(page_index, (page_id, runs));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_page(
        &self, db: &DbManager, session_id: &str, page_index: usize,
        page_id: String, width: u32, height: u32, bytes: Vec<u8>, upscaler: Option<Arc<dyn UpscaleEngine>>,
    ) -> AppResult<()> {
        if bytes.is_empty() || bytes.len() > MAX_EXPORT_PAGE_BYTES {
            return Err(AppError::Validation("单页导出图像字节长度无效或超出 64MB 上限".to_string()));
        }
        let entry = self.get_session_entry(session_id)?;
        let (book_id, img_format, include_text) = {
            let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.cancelled {
                return Err(AppError::NotFound("导出会话已取消".to_string()));
            }
            if g.finalizing {
                return Err(AppError::Validation("导出会话已开始封装，拒绝新增页面".to_string()));
            }
            g.in_flight_appends += 1;
            (g.book_id.clone(), g.image_format.clone(), g.include_text)
        };
        let _in_flight = InFlightGuard { entry: &entry };

        let belongs = list_pages(db, &book_id)?.iter().any(|p| p.id == page_id);
        if !belongs {
            return Err(AppError::Validation(format!("页面 `{page_id}` 不属于当前导出书籍 `{book_id}`")));
        }

        let (final_w, final_h, final_bytes) = if let Some(up) = upscaler {
            let dyn_img = image::load_from_memory(&bytes)
                .map_err(|e| AppError::Validation(format!("解码待超分导出页失败: {e}")))?;
            let rgb = dyn_img.to_rgb8();
            let buf = ImageBuffer { width: rgb.width(), height: rgb.height(), rgb: rgb.into_raw() };
            let out_buf = up.upscale(&buf, 0)?;
            let enc = encode_image_bytes(&out_buf, &img_format)?;
            (out_buf.width, out_buf.height, enc)
        } else {
            (width, height, bytes)
        };

        let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        let text_runs = g
            .pending_text
            .remove(&page_index)
            .and_then(|(pid, runs)| (pid == page_id).then_some(runs));
        let regions_snapshot = if include_text && text_runs.is_none() {
            list_page_regions(db, &page_id)?
        } else {
            Vec::new()
        };

        let ext = match img_format.as_str() {
            "jpeg" => "jpg",
            "webp" => "webp",
            _ => "png",
        };
        let file_path = g.tmp_dir.join(format!("{page_index:05}.{ext}"));
        fs::write(&file_path, &final_bytes)?;
        let entry_page = StoredExportPage {
            page_index,
            page_id,
            width: final_w,
            height: final_h,
            file_path,
            regions: regions_snapshot,
            text_runs,
        };
        if let Some(pos) = g.pages.iter().position(|p| p.page_index == page_index) {
            g.pages[pos] = entry_page;
        } else {
            g.pages.push(entry_page);
        }
        Ok(())
    }

    pub fn finalize_session(&self, db: &DbManager, session_id: &str) -> AppResult<ExportResult> {
        let entry = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id)
            .ok_or_else(|| AppError::NotFound("导出会话不存在或已结束".to_string()))?;

        let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        g.finalizing = true;
        g = entry
            .1
            .wait_while(g, |s| s.in_flight_appends > 0 && !s.cancelled)
            .unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        validate_export_output_path(db, &g.output_path)?;
        g.pages.sort_by_key(|p| p.page_index);
        finalize_inner(db, &g)
    }

    pub fn cancel_session(&self, session_id: &str) {
        if let Some(entry) = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session_id) {
            let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
            g.cancelled = true;
            g.pages.clear();
            g.pending_text.clear();
            entry.1.notify_all();
        }
    }
}
