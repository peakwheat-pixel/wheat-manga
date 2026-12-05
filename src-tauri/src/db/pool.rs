use std::path::Path;
use std::sync::{mpsc, Mutex, RwLock};
use std::thread::{self, JoinHandle};

use r2d2::{CustomizeConnection, Pool};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{Connection, OpenFlags};

use crate::db::paths::AppPaths;
use crate::db::schema::init_schema_and_seeds;
use crate::db::swap_tail::SwapTail;
use crate::error::{AppError, AppResult};

#[derive(Debug)]
struct WalCustomizer;

impl CustomizeConnection<Connection, rusqlite::Error> for WalCustomizer {
    fn on_acquire(&self, conn: &mut Connection) -> Result<(), rusqlite::Error> {
        apply_pragmas(conn)
    }
}

/// 每次打开连接强制执行的并发防互锁 PRAGMA（吸取旧版 TASK-060 教训）
pub fn apply_pragmas(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 15000;
         PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;",
    )
}

type WriteTask = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

struct WriterRuntime {
    tx: mpsc::Sender<WriteTask>,
    handle: JoinHandle<()>,
}

struct DbInner {
    pool: Pool<SqliteConnectionManager>,
    writer: WriterRuntime,
}

/// 线程安全数据库管理器：RwLock 护航读池 + 独立单写者线程，确保恢复期间无活跃读句柄占锁
pub struct DbManager {
    paths: AppPaths,
    inner: RwLock<Option<DbInner>>,
    /// 串行化书籍导入落库与导出提交，遵循 lock_source_commit -> DbManager::inner 锁序
    source_commit_lock: Mutex<()>,
}

impl DbManager {
    pub fn open(paths: AppPaths) -> AppResult<Self> {
        let inner = Self::start_inner(&paths.db_file)?;
        Ok(Self {
            paths,
            inner: RwLock::new(Some(inner)),
            source_commit_lock: Mutex::new(()),
        })
    }

    /// 串行保护书架原件导入与导出目标覆盖校验-替换边界
    pub fn lock_source_commit(&self) -> std::sync::MutexGuard<'_, ()> {
        self.source_commit_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start_inner(db_file: &Path) -> AppResult<DbInner> {
        let init_conn = Connection::open_with_flags(
            db_file,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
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
                    task(&mut conn);
                }
            })?;

        ready_rx
            .recv()
            .map_err(|e| AppError::Channel(format!("单写者线程启动失败: {e}")))??;

        Ok(DbInner {
            pool,
            writer: WriterRuntime { tx, handle },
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
            let out = f(conn);
            let _ = res_tx.send(out);
        });
        inner
            .writer
            .tx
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
                let _ = res_tx.send(f(conn));
            });
            inner
                .writer
                .tx
                .send(job)
                .map_err(|e| AppError::Channel(format!("投递异步写任务失败: {e}")))?;
        }
        res_rx
            .await
            .map_err(|e| AppError::Channel(format!("接收异步写回执失败: {e}")))?
    }

    /// 整库恢复专用（不含缓存等附属资源）：仅替换数据库文件
    pub fn replace_database<F>(&self, swap_fn: F) -> AppResult<()>
    where
        F: FnOnce(&AppPaths) -> AppResult<()>,
    {
        self.replace_database_with_tail(|p| swap_fn(p).map(|_| SwapTail::none()))
    }

    /// 整库恢复专用：获取排他写锁，等待所有活跃读连接与写任务结束后再原子替换数据库。
    /// 与导入落库、导出提交共用 `source_commit_lock`（锁序 source_commit_lock -> inner），
    /// 防止恢复切换到引用目标文件的新库时，导出仍按旧库的来源名单完成覆盖。
    /// `swap_fn` 在排他区内准备新文件并返回二级提交尾：新库启动成功才 commit 附属资源，
    /// 启动失败则先从 .rollback 还原旧库文件，再执行 rollback，保证库与缓存同成同败
    pub fn replace_database_with_tail<F>(&self, swap_fn: F) -> AppResult<()>
    where
        F: FnOnce(&AppPaths) -> AppResult<SwapTail>,
    {
        let _source_guard = self.lock_source_commit();
        let mut guard = self
            .inner
            .write()
            .map_err(|_| AppError::Channel("数据库排他锁异常".to_string()))?;

        if let Some(old) = guard.take() {
            drop(old.pool);
            drop(old.writer.tx);
            let _ = old.writer.handle.join();
        }

        let swap_res = swap_fn(&self.paths);
        match Self::start_inner(&self.paths.db_file) {
            Ok(new_inner) => {
                *guard = Some(new_inner);
                drop(guard);
                let committed = swap_res.map(|tail| tail.commit());
                for suffix in ["", "-wal", "-shm"] {
                    let rb = Path::new(&format!("{}{}.rollback", self.paths.db_file.display(), suffix)).to_path_buf();
                    let _ = std::fs::remove_file(rb);
                }
                committed
            }
            Err(start_err) => {
                // 新库无法打开时自动从 .rollback 还原旧库并重开连接池，防止 DbManager 永久卡在恢复态
                let mut rolled_back = false;
                for suffix in ["", "-wal", "-shm"] {
                    let target = Path::new(&format!("{}{}", self.paths.db_file.display(), suffix)).to_path_buf();
                    let rb = Path::new(&format!("{}{}.rollback", self.paths.db_file.display(), suffix)).to_path_buf();
                    if rb.exists() {
                        let _ = std::fs::remove_file(&target);
                        if std::fs::rename(&rb, &target).is_ok() && suffix.is_empty() {
                            rolled_back = true;
                        }
                    }
                }
                // 旧库文件确认还原后才把附属资源换回；还原失败则原样保留现场交由人工恢复
                let swap_err = match swap_res {
                    Ok(tail) => {
                        if rolled_back {
                            tail.rollback();
                        }
                        None
                    }
                    Err(e) => Some(e),
                };
                if rolled_back {
                    if let Ok(restored_old) = Self::start_inner(&self.paths.db_file) {
                        *guard = Some(restored_old);
                    }
                }
                Err(swap_err.unwrap_or(start_err))
            }
        }
    }
}
