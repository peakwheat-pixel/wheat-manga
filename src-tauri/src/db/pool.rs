use std::path::Path;
use std::sync::{mpsc, Mutex};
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

/// 线程安全数据库管理器：r2d2 读池 + 独立单写者线程，支持整库恢复时原子替换
pub struct DbManager {
    paths: AppPaths,
    inner: Mutex<Option<DbInner>>,
}

impl DbManager {
    pub fn open(paths: AppPaths) -> AppResult<Self> {
        let inner = Self::start_inner(&paths.db_file)?;
        Ok(Self {
            paths,
            inner: Mutex::new(Some(inner)),
        })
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

    /// 执行只读查询（从 WAL 连接池获取连接）
    pub fn read<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&Connection) -> AppResult<T>,
    {
        let pool = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| AppError::Channel("数据库状态锁异常".to_string()))?;
            let inner = guard
                .as_ref()
                .ok_or_else(|| AppError::Validation("数据库正在恢复中，请稍后重试".to_string()))?;
            inner.pool.clone()
        };
        let conn = pool.get()?;
        f(&conn)
    }

    /// 通过独立单写者通道串行执行写入或事务，严禁多线程裸写互锁
    pub fn write<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let tx = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| AppError::Channel("数据库状态锁异常".to_string()))?;
            let inner = guard
                .as_ref()
                .ok_or_else(|| AppError::Validation("数据库正在恢复中，请稍后重试".to_string()))?;
            inner.writer.tx.clone()
        };

        let (res_tx, res_rx) = mpsc::channel::<AppResult<T>>();
        let job: WriteTask = Box::new(move |conn| {
            let out = f(conn);
            let _ = res_tx.send(out);
        });
        tx.send(job)
            .map_err(|e| AppError::Channel(format!("投递写任务失败: {e}")))?;

        res_rx
            .recv()
            .map_err(|e| AppError::Channel(format!("接收写回执失败: {e}")))?
    }

    /// 整库恢复专用：暂停写队列并释放读池，原子替换数据库后重建 WAL 连接池
    pub fn replace_database<F>(&self, swap_fn: F) -> AppResult<()>
    where
        F: FnOnce(&AppPaths) -> AppResult<()>,
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| AppError::Channel("数据库状态锁异常".to_string()))?;

        if let Some(old) = guard.take() {
            drop(old.pool);
            drop(old.writer.tx);
            let _ = old.writer.handle.join();
        }

        let swap_res = swap_fn(&self.paths);
        let new_inner = Self::start_inner(&self.paths.db_file)?;
        *guard = Some(new_inner);
        swap_res
    }
}
