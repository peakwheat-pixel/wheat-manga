//! 擦除底图快速无损 PNG 原子落盘与后台有界异步写入池（将 CPU 编码与磁盘 I/O 移出 GPU 关键路径）。

use std::fs::{self, File};
use std::io::BufWriter;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use crate::ai::traits::ImageBuffer;
use crate::db::repo_pipeline_commits::commit_inpaint_done_stage;
use crate::db::repo_regions::{update_page_inpaint_result, BranchState};
use crate::db::DbManager;
use crate::error::{AppError, AppResult};

/// 零拷贝快速无损 PNG 原子落盘（CompressionType::Fast + FilterType::Sub，比默认压缩快 4-6 倍，保持源提交锁与页存活校验）
pub(crate) fn save_clean_png_fast_atomic(
    db: &DbManager,
    book_id: &str,
    page_id: &str,
    buf: &ImageBuffer,
) -> AppResult<()> {
    let expected = (buf.width as usize).saturating_mul(buf.height as usize).saturating_mul(3);
    if buf.width == 0 || buf.height == 0 || buf.rgb.len() != expected {
        return Err(AppError::Validation("保存擦除图像缓冲区尺寸无效".to_string()));
    }
    let _guard = db.lock_source_commit();
    let page_alive = db.read(|conn| {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND book_id = ?2)",
            rusqlite::params![page_id, book_id],
            |r| r.get::<_, bool>(0),
        )?)
    })?;
    if !page_alive {
        return Err(AppError::Validation("页面已被删除，放弃写入擦除底图".to_string()));
    }
    let dest = db.checked_clean_target(book_id, page_id)?;
    let parent = dest.parent().ok_or_else(|| AppError::Validation("缓存路径无父目录".into()))?;
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("clean");
    let tmp = parent.join(format!(".{stem}.{}.tmp.png", uuid::Uuid::new_v4()));

    let write_res = (|| -> AppResult<()> {
        let file = File::create(&tmp).map_err(|e| AppError::Validation(format!("创建临时擦除底图失败: {e}")))?;
        let writer = BufWriter::with_capacity(256 * 1024, file);
        let encoder = PngEncoder::new_with_quality(writer, CompressionType::Fast, FilterType::Sub);
        encoder
            .write_image(&buf.rgb, buf.width, buf.height, ExtendedColorType::Rgb8)
            .map_err(|e| AppError::Validation(format!("编码擦除底图失败: {e}")))?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Validation(format!("原子替换擦除底图失败: {e}")));
    }
    Ok(())
}

pub(crate) struct CleanWriteTask {
    pub book_id: String,
    pub page_id: String,
    pub page_index: usize,
    pub inpaint_only: bool,
    pub painting_ids: Vec<String>,
    pub clean_rel: String,
    pub image: ImageBuffer,
    pub gpu_elapsed_ms: u64,
}

pub(crate) struct CleanWriteOutcome {
    pub page_id: String,
    pub page_index: usize,
    pub inpaint_only: bool,
    pub gpu_elapsed_ms: u64,
    pub result: AppResult<()>,
}

/// 后台异步落盘池：2 个工作线程 + 有界 4 槽通道，执行快速 PNG 编码与单事务状态落库
pub(crate) struct AsyncCleanWriter {
    tx: Option<SyncSender<CleanWriteTask>>,
    done_rx: Receiver<CleanWriteOutcome>,
    workers: Vec<JoinHandle<()>>,
}

impl AsyncCleanWriter {
    pub(crate) fn spawn(db: Arc<DbManager>, worker_count: usize, queue_cap: usize) -> Self {
        let (tx, rx) = mpsc::sync_channel::<CleanWriteTask>(queue_cap.max(1));
        let (done_tx, done_rx) = mpsc::channel::<CleanWriteOutcome>();
        let rx_shared = Arc::new(Mutex::new(rx));
        let threads = worker_count.clamp(1, 4);
        let mut workers = Vec::with_capacity(threads);

        for _ in 0..threads {
            let db_c = Arc::clone(&db);
            let rx_c = Arc::clone(&rx_shared);
            let dtx = done_tx.clone();
            workers.push(std::thread::spawn(move || loop {
                let task = {
                    let guard = rx_c.lock().unwrap_or_else(|e| e.into_inner());
                    guard.recv().ok()
                };
                let Some(task) = task else { break };
                let res = save_clean_png_fast_atomic(&db_c, &task.book_id, &task.page_id, &task.image).and_then(|_| {
                    commit_inpaint_done_stage(&db_c, task.page_id.clone(), task.painting_ids, task.clean_rel)
                });
                if let Err(ref e) = res {
                    crate::logging::log_error("pipeline", "inpaint", &e.to_string(), serde_json::json!({ "page_id": task.page_id }));
                    let _ = update_page_inpaint_result(
                        &db_c,
                        task.page_id.clone(),
                        BranchState::Failed,
                        None,
                        Some(format!("擦除失败: {e}")),
                    );
                }
                let _ = dtx.send(CleanWriteOutcome {
                    page_id: task.page_id,
                    page_index: task.page_index,
                    inpaint_only: task.inpaint_only,
                    gpu_elapsed_ms: task.gpu_elapsed_ms,
                    result: res,
                });
            }));
        }

        Self {
            tx: Some(tx),
            done_rx,
            workers,
        }
    }

    pub(crate) fn submit(&self, task: CleanWriteTask) -> AppResult<()> {
        let Some(ref tx) = self.tx else {
            return Err(AppError::Channel("异步底图写入通道已关闭".to_string()));
        };
        tx.send(task).map_err(|_| AppError::Channel("异步底图写入工作线程已退出".to_string()))
    }

    pub(crate) fn drain_ready(&self) -> Vec<CleanWriteOutcome> {
        let mut out = Vec::new();
        while let Ok(item) = self.done_rx.try_recv() {
            out.push(item);
        }
        out
    }

    pub(crate) fn finish(mut self) -> Vec<CleanWriteOutcome> {
        self.tx.take();
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
        self.drain_ready()
    }
}

impl Drop for AsyncCleanWriter {
    fn drop(&mut self) {
        self.tx.take();
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}
