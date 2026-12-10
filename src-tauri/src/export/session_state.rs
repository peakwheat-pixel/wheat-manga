//! 单个导出会话的可变状态：页面暂存、在途追加计数与取消 / 封装标记

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use crate::export::pdf_text::PdfTextRun;
use crate::export::types::{StoredExportPage, TargetSnapshot};

pub(crate) struct ExportSession {
    pub(crate) _lease: Option<crate::state::ExportLease>,
    pub(crate) book_id: String,
    pub(crate) export_format: String,
    pub(crate) image_format: String,
    pub(crate) output_path: PathBuf,
    /// 会话开始时目标文件的状态，提交时据此拒绝覆盖期间被新建或改写的文件
    pub(crate) target_snapshot: TargetSnapshot,
    pub(crate) tmp_dir: PathBuf,
    pub(crate) upscale_enabled: bool,
    pub(crate) include_text: bool,
    /// 最近一次活动（页面追加、文本快照）的时刻，供空闲回收判断
    pub(crate) last_activity: Instant,
    /// 用户已请求取消：封装最多进行到提交点为止
    pub(crate) cancelled: bool,
    /// 已进入封装：拒绝新增页面与文本快照
    pub(crate) finalizing: bool,
    /// 成品已提交：此后取消不再生效，避免界面显示「已取消」而文件已经写出
    pub(crate) finalized: bool,
    pub(crate) in_flight_appends: usize,
    pub(crate) pages: Vec<StoredExportPage>,
    pub(crate) pending_text: HashMap<usize, (String, Vec<PdfTextRun>)>,
}

impl ExportSession {
    pub(crate) fn touch(&mut self) {
        self.last_activity = Instant::now();
    }
}

impl Drop for ExportSession {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

pub(crate) type SessionEntry = Arc<(Mutex<ExportSession>, Condvar)>;

/// 在途追加计数守卫：无论追加成功与否都会递减计数并唤醒等待中的封装
pub(crate) struct InFlightGuard<'a> {
    pub(crate) entry: &'a SessionEntry,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.entry.0.lock().unwrap_or_else(|e| e.into_inner());
        g.in_flight_appends = g.in_flight_appends.saturating_sub(1);
        self.entry.1.notify_all();
    }
}
