use super::{paths::AppPaths, DbManager};
use crate::error::{AppError, AppResult};
use rusqlite::Connection;
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !reserved(id)
}

pub(super) fn reserved(s: &str) -> bool {
    let base = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        base.strip_prefix(*p).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn plain_entry(path: &Path) -> AppResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let linked = meta.is_symlink();
    if linked {
        return Err(AppError::Validation(format!(
            "拒绝链接或重解析点 {}",
            path.display()
        )));
    }
    Ok(())
}

fn comparable(path: &Path) -> AppResult<PathBuf> {
    let mut base = path;
    let mut suffix = Vec::new();
    while !base.try_exists()? {
        let Some(name) = base.file_name() else { break };
        suffix.push(name);
        base = base.parent().unwrap_or(Path::new(""));
    }
    let mut resolved = fs::canonicalize(if base.as_os_str().is_empty() {
        Path::new(".")
    } else {
        base
    })?;
    for name in suffix.into_iter().rev() {
        resolved.push(name);
    }
    if cfg!(windows) {
        Ok(PathBuf::from(resolved.to_string_lossy().to_lowercase()))
    } else {
        Ok(resolved)
    }
}

impl AppPaths {
    pub(crate) fn check_import_source(&self, path: &Path) -> AppResult<()> {
        let resolved = comparable(path)?;
        for dir in [
            self.root.join("cache"),
            self.root.join("export-staging"),
            self.backups_dir.clone(),
            self.logs_dir.clone(),
            self.root.join(".restore-recovery"),
        ] {
            if resolved.starts_with(comparable(&dir)?) {
                return Err(AppError::Validation(
                    "不能将应用可替换的缓存或备份作为漫画原件".into(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn checked_book_cache(&self, book_id: &str) -> AppResult<PathBuf> {
        if !valid_id(book_id) {
            return Err(AppError::Validation("非法书籍 ID".into()));
        }
        let dir = self.clean_cache_dir.join(book_id);
        for p in [&self.root.join("cache"), &self.clean_cache_dir, &dir] {
            plain_entry(p)?;
        }
        Ok(dir)
    }

    pub(crate) fn checked_book_thumb_cache(&self, book_id: &str) -> AppResult<PathBuf> {
        if !valid_id(book_id) {
            return Err(AppError::Validation("非法书籍 ID".into()));
        }
        let dir = self.thumb_cache_dir.join(book_id);
        for p in [&self.root.join("cache"), &self.thumb_cache_dir, &dir] {
            plain_entry(p)?;
        }
        Ok(dir)
    }

    pub fn checked_clean_target(&self, book_id: &str, page_id: &str) -> AppResult<PathBuf> {
        if !valid_id(page_id) {
            return Err(AppError::Validation("非法页面 ID".into()));
        }
        let dir = self.checked_book_cache(book_id)?;
        fs::create_dir_all(&dir)?;
        self.checked_book_cache(book_id)?;
        let canonical = fs::canonicalize(&dir)?;
        if canonical.parent() != Some(fs::canonicalize(&self.clean_cache_dir)?.as_path()) {
            return Err(AppError::Validation("缓存目录越界".into()));
        }
        let dest = canonical.join(format!("{page_id}.png"));
        plain_entry(&dest)?;
        Ok(dest)
    }

    pub fn checked_thumb_target(&self, book_id: &str, page_id: &str) -> AppResult<PathBuf> {
        if !valid_id(page_id) {
            return Err(AppError::Validation("非法页面 ID".into()));
        }
        let dir = self.checked_book_thumb_cache(book_id)?;
        fs::create_dir_all(&dir)?;
        self.checked_book_thumb_cache(book_id)?;
        let canonical = fs::canonicalize(&dir)?;
        if canonical.parent() != Some(fs::canonicalize(&self.thumb_cache_dir)?.as_path()) {
            return Err(AppError::Validation("缩略图缓存目录越界".into()));
        }
        let dest = canonical.join(format!("{page_id}.jpg"));
        plain_entry(&dest)?;
        Ok(dest)
    }
}

// 先只比较数据库中的路径。未经确认的备份来源（尤其是 UNC）不能触发任何文件访问。
pub(super) fn sources(conn: &Connection) -> AppResult<HashSet<PathBuf>> {
    let mut stmt = conn.prepare(
        "SELECT COALESCE(c.source_type, b.source_type), COALESCE(c.source_path, b.source_path), p.rel_path
         FROM books b
         LEFT JOIN pages p ON p.book_id = b.id
         LEFT JOIN chapters c ON c.id = p.chapter_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = HashSet::new();
    while let Some(r) = rows.next()? {
        let kind: String = r.get(0)?;
        let root = PathBuf::from(r.get::<_, String>(1)?);
        let rel = r.get::<_, Option<String>>(2)?.map(PathBuf::from);
        match (kind.as_str(), rel) {
            ("images", Some(p)) => {
                out.insert(p);
            }
            ("folder", Some(p)) => {
                if p.as_os_str().is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
                    return Err(AppError::Validation("非法文件夹页面路径".into()));
                }
                out.insert(root.join(p));
            }
            ("images" | "collection" | "quick", None) => (),
            _ => {
                out.insert(root);
            }
        }
    }
    let mut cstmt = conn.prepare(
        "SELECT source_path FROM chapters WHERE source_type IN ('folder', 'zip', 'cbz', 'pdf')",
    )?;
    let mut crows = cstmt.query([])?;
    while let Some(r) = crows.next()? {
        out.insert(PathBuf::from(r.get::<_, String>(0)?));
    }
    Ok(out)
}

/// 全库来源是否落在缓存目录之内的结论。保存底图的目标永远在缓存目录之下，
/// 所以「没有任何来源落在缓存目录里」对每一页都成立，不必逐页重算
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Overlap {
    Unverified,
    Clean,
    /// 有来源解析到缓存目录里（修复前导入的存量或外部改动）：每个目标都要逐页精确比对
    Tainted,
}

impl DbManager {
    // 调用者须从检查到实际改名/删除始终持有来源提交锁。
    pub(super) fn reject_referenced_cache(&self, target: &Path) -> AppResult<()> {
        let mut state = self.source_overlap.lock().unwrap_or_else(|e| e.into_inner());
        if *state == Overlap::Unverified {
            let paths = self.read(sources)?;
            *state = if reject_cache_overlap(&paths, &self.paths.clean_cache_dir).is_ok() {
                Overlap::Clean
            } else {
                Overlap::Tainted
            };
        }
        if *state == Overlap::Clean {
            return Ok(());
        }
        let paths = self.read(sources)?;
        reject_cache_overlap(&paths, target)
    }
    pub fn checked_clean_target(&self, book_id: &str, page_id: &str) -> AppResult<PathBuf> {
        let path = self.paths().checked_clean_target(book_id, page_id)?;
        self.reject_referenced_cache(&path)?;
        Ok(path)
    }
}
/// 调用者持有来源提交锁。本机备份归档不可能是网络共享文件，目标在本地时跳过离线 UNC 探测以免阻塞删除备份。
pub(super) fn reject_referenced_backup(db: &DbManager, target: &Path) -> AppResult<()> {
    reject_overlap(&db.read(sources)?, target, !is_network_path(target))
}

pub(super) fn reject_cache_overlap(paths: &HashSet<PathBuf>, target: &Path) -> AppResult<()> {
    reject_overlap(paths, target, true)
}

fn reject_overlap(paths: &HashSet<PathBuf>, target: &Path, skip_network: bool) -> AppResult<()> {
    let key = comparable(target)?;
    for p in paths {
        // 网络位置上的路径不可能是本机缓存文件的别名：硬链接不能跨文件系统，而 SMB 共享上
        // 指向本机的符号链接需要特权才能解析。跳过它们，否则离线 NAS 来源会让每页擦除都等到网络超时
        if skip_network && is_network_path(p) {
            continue;
        }
        if comparable(p)?.starts_with(&key) {
            return Err(AppError::Validation(format!(
                "目标仍被书架作为原件引用，已停止写入或删除 {}",
                p.display()
            )));
        }
    }
    Ok(())
}

fn is_network_path(p: &Path) -> bool {
    use std::path::Prefix;
    matches!(
        p.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// 删除缓存目录；失败（被占用、权限不足）时记入 errors.jsonl，避免残留无人知晓
pub(super) fn remove_cache_dir(dir: &Path) {
    match fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log_cache_remove_failure("dir", dir, &e),
    }
}

/// 删除单个缓存文件；失败时记入 errors.jsonl
pub(super) fn remove_cache_file(file: &Path) {
    match fs::remove_file(file) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log_cache_remove_failure("file", file, &e),
    }
}

fn log_cache_remove_failure(kind: &str, target: &Path, err: &std::io::Error) {
    crate::logging::log_error(
        "db",
        "cache_remove",
        "删除缓存失败，缓存残留在磁盘上",
        serde_json::json!({ "kind": kind, "path": target.display().to_string(), "error": err.to_string() }),
    );
}
