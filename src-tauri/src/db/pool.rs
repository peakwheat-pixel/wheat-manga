use std::path::Path;
use std::sync::{mpsc, Mutex, RwLock};
use std::thread::{self, JoinHandle};

use r2d2::{CustomizeConnection, Pool};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{Connection, OpenFlags};

use crate::db::paths::AppPaths;
use crate::db::schema::init_schema_and_seeds;

use crate::error::{AppError, AppResult};

#[derive(Debug)]
struct WalCustomizer;

impl CustomizeConnection<Connection, rusqlite::Error> for WalCustomizer {
    fn on_acquire(&self, conn: &mut Connection) -> Result<(), rusqlite::Error> {
        apply_pragmas(conn)
    }
}

/// 每次打开连接强制执行的并发防互锁 PRAGMA（吸取旧版 TASK-060 教训）。
/// busy_timeout 必须排在最前：新连接设置 WAL 模式要先取数据库文件的共享锁并打开 wal-index，
/// 没有超时保护时一旦撞上写连接的检查点窗口就会立刻报 database is locked
pub fn apply_pragmas(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 15000;
         PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;",
    )
}

type WriteTask = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

/// 运行一个写任务并接住其中的 panic：单个闭包 panic 不能拖垮单写者线程，
/// 转成 AppError 回给调用方并记入 errors.jsonl，线程继续服务后续写入
fn run_write_task<T>(f: impl FnOnce(&mut Connection) -> AppResult<T>, conn: &mut Connection) -> AppResult<T> {
    let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(conn))) {
        Ok(out) => return out,
        Err(payload) => payload,
    };
    let detail = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "未知 panic".to_string());
    crate::logging::log_error("db", "writer_panic", "数据库写任务发生 panic，已跳过该次写入", serde_json::json!({ "detail": detail }));
    Err(AppError::Channel(format!("数据库写任务发生 panic，已跳过该次写入: {detail}")))
}

struct WriterRuntime {
    tx: Option<mpsc::Sender<WriteTask>>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for WriterRuntime {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub(super) struct DbInner {
    pool: Pool<SqliteConnectionManager>,
    writer: WriterRuntime,
}

/// 线程安全数据库管理器：RwLock 护航读池 + 独立单写者线程，确保恢复期间无活跃读句柄占锁
pub struct DbManager {
    pub(super) paths: AppPaths,
    inner: RwLock<Option<DbInner>>,
    /// 串行化书籍导入落库与导出提交，遵循 lock_source_commit -> DbManager::inner 锁序
    source_commit_lock: Mutex<()>,
    /// 全库来源是否落在缓存目录之内的结论；来源集合变化后回到未验证。锁序：本锁 -> DbManager::inner
    pub(super) source_overlap: Mutex<super::source_guard::Overlap>,
}

impl DbManager {
    pub fn open(paths: AppPaths) -> AppResult<Self> {
        super::restore_swap::check_startup(&paths)?;
        let inner = Self::start_inner(&paths.db_file, true)?;
        Ok(Self {
            paths,
            inner: RwLock::new(Some(inner)),
            source_commit_lock: Mutex::new(()),
            source_overlap: Mutex::new(super::source_guard::Overlap::Unverified),
        })
    }

    /// 串行保护书架原件导入与导出目标覆盖校验-替换边界
    pub fn lock_source_commit(&self) -> std::sync::MutexGuard<'_, ()> {
        self.source_commit_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 来源集合变化（导入落库、删书、整库恢复）后调用：下次写缓存或删缓存前重新核对
    pub(crate) fn invalidate_source_overlap(&self) {
        *self.source_overlap.lock().unwrap_or_else(|e| e.into_inner()) = super::source_guard::Overlap::Unverified;
    }

    pub(super) fn start_inner(db_file: &Path, create: bool) -> AppResult<DbInner> {
        let init_conn = Connection::open_with_flags(
            db_file,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | if create {
                    OpenFlags::SQLITE_OPEN_CREATE
                } else {
                    OpenFlags::empty()
                },
        )?;
        apply_pragmas(&init_conn)?;
        init_schema_and_seeds(&init_conn)?;
        drop(init_conn);

        let manager = SqliteConnectionManager::file(db_file);
        let pool = Pool::builder()
            .max_size(8)
            .connection_customizer(Box::new(WalCustomizer))
            .build(manager)?;

        let db_path = db_file.to_path_buf();
        let (tx, rx) = mpsc::channel::<WriteTask>();
        let (ready_tx, ready_rx) = mpsc::channel::<AppResult<()>>();

        let handle = thread::Builder::new()
            .name("sqlite-single-writer".to_string())
            .spawn(move || {
                let mut conn = match Connection::open(&db_path) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(AppError::Db(e)));
                        return;
                    }
                };
                if let Err(e) = apply_pragmas(&conn) {
                    let _ = ready_tx.send(Err(AppError::Db(e)));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                while let Ok(task) = rx.recv() {
                    // 兜底：任务封装自身 panic 时也不让写者线程退出，否则之后所有写入都会失败直到重启
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task(&mut conn))).is_err() {
                        crate::logging::log_error("db", "writer_task_panic", "写者线程任务 panic，线程已继续运行", serde_json::json!({}));
                    }
                }
            })?;

        ready_rx
            .recv()
            .map_err(|e| AppError::Channel(format!("单写者线程启动失败: {e}")))??;

        Ok(DbInner {
            pool,
            writer: WriterRuntime {
                tx: Some(tx),
                handle: Some(handle),
            },
        })
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    /// 执行只读查询（持有读锁直到连接归还，防止整库恢复期间出现未释放连接）
    pub fn read<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&Connection) -> AppResult<T>,
    {
        let guard = self
            .inner
            .read()
            .map_err(|_| AppError::Channel("数据库读锁异常".to_string()))?;
        let inner = guard
            .as_ref()
            .ok_or_else(|| AppError::Validation("数据库正在恢复中，请稍后重试".to_string()))?;
        let conn = inner.pool.get()?;
        f(&conn)
    }

    /// 通过独立单写者通道串行执行写入或事务（写操作同时持读锁避免与整库替换交叉）
    pub fn write<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let guard = self
            .inner
            .read()
            .map_err(|_| AppError::Channel("数据库状态锁异常".to_string()))?;
        let inner = guard
            .as_ref()
            .ok_or_else(|| AppError::Validation("数据库正在恢复中，请稍后重试".to_string()))?;

        let (res_tx, res_rx) = mpsc::channel::<AppResult<T>>();
        let job: WriteTask = Box::new(move |conn| {
            let _ = res_tx.send(run_write_task(f, conn));
        });
        inner
            .writer
            .tx
            .as_ref()
            .ok_or_else(|| AppError::Channel("写者通道已关闭".to_string()))?
            .send(job)
            .map_err(|e| AppError::Channel(format!("投递写任务失败: {e}")))?;

        res_rx
            .recv()
            .map_err(|e| AppError::Channel(format!("接收写回执失败: {e}")))?
    }

    /// 异步写入（基于 tokio::sync::oneshot，不在异步任务内阻塞工作线程）
    pub async fn write_async<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let (res_tx, res_rx) = tokio::sync::oneshot::channel::<AppResult<T>>();
        {
            let guard = self
                .inner
                .read()
                .map_err(|_| AppError::Channel("数据库状态锁异常".to_string()))?;
            let inner = guard
                .as_ref()
                .ok_or_else(|| AppError::Validation("数据库正在恢复中，请稍后重试".to_string()))?;
            let job: WriteTask = Box::new(move |conn| {
                let _ = res_tx.send(run_write_task(f, conn));
            });
            inner
                .writer
                .tx
                .as_ref()
                .ok_or_else(|| AppError::Channel("写者通道已关闭".to_string()))?
                .send(job)
                .map_err(|e| AppError::Channel(format!("投递异步写任务失败: {e}")))?;
        }
        res_rx
            .await
            .map_err(|e| AppError::Channel(format!("接收异步写回执失败: {e}")))?
    }

    pub(crate) fn replace_staged(&self, stage: &Path, trust: super::restore_swap::Trust) -> AppResult<()> {
        let _source = self.lock_source_commit();
        let mut guard = self
            .inner
            .write()
            .map_err(|_| AppError::Channel("数据库排他锁异常".into()))?;
        let old = guard
            .take()
            .ok_or_else(|| AppError::Validation("请先处理未完成的数据库恢复".into()))?;
        drop(old.pool);
        drop(old.writer);
        let result = super::restore_swap::replace(&self.paths, stage, trust, &mut guard);
        // 先释放库的写锁再作废来源结论，保持「结论锁 -> 库锁」的单向锁序
        drop(guard);
        self.invalidate_source_overlap();
        result
    }
}
