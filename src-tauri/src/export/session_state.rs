//! 单个导出会话的可变状态：页面暂存、在途追加计数与取消 / 封装标记

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use crate::export::chapter_layout::ExportChapterMap;
use crate::export::comic_info::ExportBookMeta;
use crate::export::pdf_text::PdfTextRun;
use crate::export::types::{ExportTarget, StoredExportPage};

pub(crate) struct ExportSession {
    pub(crate) _lease: Option<crate::state::ExportLease>,
    pub(crate) book_id: String,
    pub(crate) export_format: String,
    pub(crate) image_format: String,
    pub(crate) target: ExportTarget,
    pub(crate) tmp_dir: PathBuf,
    pub(crate) upscale_enabled: bool,
    pub(crate) include_text: bool,
    /// 会话开始时缓存的合法页面 ID 集合，供追加页/文本层 O(1) 校验归属
    pub(crate) valid_page_ids: HashSet<String>,
    /// 会话开始时缓存的章节映射，供封装期按话分目录/分包
    pub(crate) chapter_map: ExportChapterMap,
    /// 会话开始时缓存的书籍元数据，供 CBZ 写入 `ComicInfo.xml`
    pub(crate) book_meta: ExportBookMeta,
    /// 递增写入序号：锁外并发写盘时生成唯一暂存文件名，避免同页覆写踩踏
    pub(crate) next_file_seq: u64,
    /// 最近一次活动（页面追加、文本快照）的时刻，供空闲回收判断
    pub(crate) last_activity: Instant,
    /// 用户已请求取消：封装最多进行到提交点为止
    pub(crate) cancelled: bool,
    /// 跨阶段无锁取消令牌：封装循环逐页轮询，取消时立即中断拷贝
    pub(crate) cancel_flag: Arc<AtomicBool>,
    /// 已进入封装：拒绝新增页面与文本快照
    pub(crate) finalizing: bool,
    /// 成品已提交：此后取消不再生效，避免界面显示「已取消」而文件已经写出
    pub(crate) finalized: bool,
    pub(crate) in_flight_appends: usize,
    pub(crate) pages: HashMap<usize, StoredExportPage>,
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
