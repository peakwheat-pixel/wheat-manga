use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use uuid::Uuid;

use crate::ai::traits::{ImageBuffer, UpscaleEngine};
use crate::db::repo_books::{get_book_summary, list_pages};
use crate::db::repo_regions::list_page_regions;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::archive::{encode_image_bytes, stage_export_output};
use crate::export::export_fs::validate_export_output_path;
use crate::export::pdf_text::PdfTextRun;
use crate::export::session_state::{ExportSession, InFlightGuard, SessionEntry};
use crate::export::staging::write_owner_marker;
use crate::export::types::{BeginExportInput, ExportResult, FinalizeJob, StagedExport, StoredExportPage, TargetSnapshot};

const MAX_EXPORT_PAGE_BYTES: usize = 64 * 1024 * 1024;

pub struct ExportManager {
    pub(super) sessions: Mutex<HashMap<String, SessionEntry>>,
    /// 保存对话框选定的路径与一次性令牌；路径只在 Rust 侧（见 `path_grant`）
    pub(super) path_grants: crate::export::path_grant::PathGrants,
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
            path_grants: Default::default(),
        }
    }

    /// 仅供测试：不带导出锁开始会话。界面入口必须走 [`Self::begin_with_lease`]
    #[cfg(test)]
    pub fn begin_session(&self, db: &DbManager, input: BeginExportInput) -> AppResult<String> {
        self.begin_inner(db, input, None)
    }

    /// 界面入口：调用方必须已持有导出锁（与流水线、精修写入互斥），锁随会话生存
    pub(crate) fn begin_with_lease(&self, db: &DbManager, input: BeginExportInput, lease: crate::state::ExportLease) -> AppResult<String> {
        self.begin_inner(db, input, Some(lease))
    }

    fn begin_inner(&self, db: &DbManager, input: BeginExportInput, lease: Option<crate::state::ExportLease>) -> AppResult<String> {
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
        let target_snapshot = TargetSnapshot::capture(&output_path);
        let root = db.paths().root.canonicalize()?;
        let staging = root.join("export-staging");
        fs::create_dir_all(&staging)?;
        if staging.canonicalize()? != staging { return Err(AppError::Validation("导出暂存目录不可重定向".into())); }
        let tmp_dir = staging.join(format!("nmv2-export-{sid}"));
        fs::create_dir(&tmp_dir)?;
        write_owner_marker(&tmp_dir, &sid)?;
        let session = ExportSession {
            _lease: lease,
            book_id: input.book_id,
            export_format: input.export_format,
            image_format: input.image_format,
            output_path,
            target_snapshot,
            tmp_dir,
            upscale_enabled: input.upscale_enabled,
            include_text: input.include_text,
            last_activity: Instant::now(),
            cancelled: false,
            finalizing: false,
            finalized: false,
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

    pub(crate) fn get_session_entry(&self, session_id: &str) -> AppResult<SessionEntry> {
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
        g.touch();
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
            g.touch();
            (g.book_id.clone(), g.image_format.clone(), g.include_text)
        };
        let _in_flight = InFlightGuard { entry: &entry };

        let belongs = list_pages(db, &book_id)?.iter().any(|p| p.id == page_id);
        if !belongs {
            return Err(AppError::Validation(format!("页面 `{page_id}` 不属于当前导出书籍 `{book_id}`")));
        }

        let final_bytes = if let Some(up) = upscaler {
            let dyn_img = crate::media::image_limits::decode_bounded(&bytes)
                .map_err(|e| AppError::Validation(format!("解码待超分导出页失败: {e}")))?;
            let rgb = dyn_img.to_rgb8();
            let buf = ImageBuffer { width: rgb.width(), height: rgb.height(), rgb: rgb.into_raw() };
            let out_buf = up.upscale(&buf, 0)?;
            encode_image_bytes(&out_buf, &img_format)?
        } else {
            bytes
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
            // 记录排版快照所在的源位图尺寸：超分只改变落盘像素数，不改变页面与文本层的坐标系
            source_width: width,
            source_height: height,
            file_path,
            regions: regions_snapshot,
            text_runs,
        };
        if let Some(pos) = g.pages.iter().position(|p| p.page_index == page_index) {
            g.pages[pos] = entry_page;
        } else {
            g.pages.push(entry_page);
        }
        g.touch();
        Ok(())
    }

    /// 封装会话：写出成品并提交。会话在全程保留在会话表中，
    /// 用户在封装期间发起的取消才能在提交点被看到；结束后才移出会话表
    pub fn finalize_session(&self, db: &DbManager, session_id: &str) -> AppResult<ExportResult> {
        let entry = self.get_session_entry(session_id)?;
        // 只有成功取得封装权的调用负责移除会话。
        let job = self.begin_finalize(&entry)?;
        let result = (|| {
            validate_export_output_path(db, &job.output_path)?;
            let staged = stage_export_output(&job)?;
            self.commit_staged(db, &entry, staged)
        })();
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session_id);
        result
    }

    /// 置封装标记、等待在途追加结束，然后取出页面快照
    pub(crate) fn begin_finalize(&self, entry: &SessionEntry) -> AppResult<FinalizeJob> {
        let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        if g.finalizing {
            return Err(AppError::Validation("导出会话已在封装中".to_string()));
        }
        g.finalizing = true;
        g = entry
            .1
            .wait_while(g, |s| s.in_flight_appends > 0 && !s.cancelled)
            .unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        // 页面可能乱序追加，成品必须按页码升序
        g.pages.sort_by_key(|p| p.page_index);
        Ok(FinalizeJob {
            export_format: g.export_format.clone(),
            include_text: g.include_text,
            output_path: g.output_path.clone(),
            target_snapshot: g.target_snapshot.clone(),
            pages: std::mem::take(&mut g.pages),
        })
    }

    /// 提交点：持会话锁复核取消标记后提交成品，使「取消」与「提交」严格有序。
    /// 持锁期间到达的取消会等待提交完成，随后看到 `finalized` 而不生效，导出以成功回执结束
    pub(crate) fn commit_staged(&self, db: &DbManager, entry: &SessionEntry, staged: StagedExport) -> AppResult<ExportResult> {
        let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.cancelled {
            return Err(AppError::NotFound("导出会话已取消".to_string()));
        }
        let result = staged.commit(db);
        g.finalized = true;
        result
    }

    /// 请求取消：标记后立即移出会话表，此后该会话 id 不可再用。
    /// 已提交完成的会话不受影响；正在封装的会话会在提交点看到标记并丢弃暂存成品
    pub fn cancel_session(&self, session_id: &str) {
        let Some(entry) = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(session_id).cloned() else {
            return;
        };
        {
            let mut g = entry.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.finalized {
                return;
            }
            g.cancelled = true;
            g.pages.clear();
            g.pending_text.clear();
        }
        entry.1.notify_all();
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session_id);
    }
}
