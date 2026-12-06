use super::{
    backup::create_snapshot,
    paths::AppPaths,
    pool::{DbInner, DbManager},
    source_guard::{plain_entry, reject_cache_overlap, sources},
};
use crate::error::{AppError, AppResult};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

pub(crate) enum Trust {
    #[cfg(test)]
    Local,
    Confirmed(Option<String>),
}

const FILES: [&str; 4] = [
    "library.sqlite",
    "library.sqlite-wal",
    "library.sqlite-shm",
    "library.sqlite-journal",
];

pub(super) fn check_startup(paths: &AppPaths) -> AppResult<()> {
    for name in [
        ".restore-recovery",
        "library.sqlite.rollback",
        "library.sqlite-wal.rollback",
        "library.sqlite-shm.rollback",
    ] {
        let path = paths.root.join(name);
        if path.try_exists()? {
            return Err(AppError::Validation(format!(
                "发现未完成的恢复，请保留现场并先核对 {} 和 pre-restore 备份",
                path.display()
            )));
        }
    }
    Ok(())
}

fn prepare(paths: &AppPaths, stage: &Path, trust: Trust) -> AppResult<()> {
    check_startup(paths)?;
    let old = Connection::open_with_flags(&paths.db_file, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let new = Connection::open_with_flags(stage.join("library.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let current = sources(&old)?;
    let proposed = sources(&new)?;
    let mut added = proposed.difference(&current).collect::<Vec<_>>();
    added.sort();
    let mut hasher = Sha256::new();
    for p in &added {
        let bytes = p.as_os_str().as_encoded_bytes();
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(bytes);
    }
    let digest = format!("{:x}", hasher.finalize());
    let approved = match trust {
        #[cfg(test)]
        Trust::Local => true,
        Trust::Confirmed(value) => value.as_deref() == Some(digest.as_str()),
    };
    if !approved && !added.is_empty() {
        let preview = added
            .iter()
            .take(6)
            .map(|p| format!("{:?}", p).chars().take(180).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(AppError::Validation(format!("NM_TRUST_SOURCES:{digest}\n备份引用了 {} 个新增来源（最多显示 6 项）。恢复后书架可能自动读取本机或网络文件。仅在信任整个备份时继续。\n{preview}",added.len())));
    }
    for p in &proposed {
        paths.check_import_source(p)?;
    }
    reject_cache_overlap(&current, &paths.clean_cache_dir)?;
    create_snapshot(paths, &old, true, "pre-restore")?;
    Ok(())
}

struct Exchange {
    recovery: PathBuf,
    moved: Vec<(PathBuf, PathBuf)>,
    installed_db: bool,
    installed_cache: bool,
}

impl Exchange {
    fn stash(&mut self, path: &Path, name: &str) -> AppResult<()> {
        plain_entry(path)?;
        if path.try_exists()? {
            let old = self.recovery.join(name);
            fs::rename(path, &old)?;
            self.moved.push((path.to_owned(), old));
        }
        Ok(())
    }

    fn install(&mut self, paths: &AppPaths, stage: &Path) -> AppResult<DbInner> {
        for name in FILES {
            self.stash(&paths.root.join(name), name)?;
        }
        self.stash(&paths.clean_cache_dir, "clean")?;
        fs::rename(stage.join("library.sqlite"), &paths.db_file)?;
        self.installed_db = true;
        fs::rename(stage.join("cache/clean"), &paths.clean_cache_dir)?;
        self.installed_cache = true;
        DbManager::start_inner(&paths.db_file, false)
    }

    fn rollback(&self, paths: &AppPaths) -> AppResult<()> {
        // 先移开新代文件，包括旧代本来没有的 WAL/SHM。任一步失败都保留现场。
        if self.installed_db {
            for name in FILES {
                let path = paths.root.join(name);
                if path.try_exists()? {
                    fs::rename(path, self.recovery.join(format!("failed-{name}")))?;
                }
            }
        }
        if self.installed_cache {
            fs::rename(&paths.clean_cache_dir, self.recovery.join("failed-clean"))?;
        }
        for (path, old) in self.moved.iter().rev() {
            fs::rename(old, path)?;
        }
        Ok(())
    }
}

fn stopped(path: &Path, original: &AppError, rollback: AppError) -> AppError {
    AppError::Validation(format!(
        "恢复失败（{original}），旧库或缓存未能完整恢复（{rollback}）。已停用写入，请保留 {} 和 pre-restore 备份",
        path.display()
    ))
}

pub(super) fn replace(paths: &AppPaths, stage: &Path, trust: Trust, slot: &mut Option<DbInner>) -> AppResult<()> {
    let recovery = paths.root.join(".restore-recovery");
    if let Err(err) = prepare(paths, stage, trust).and_then(|_| Ok(fs::create_dir(&recovery)?)) {
        *slot = Some(DbManager::start_inner(&paths.db_file, false).map_err(|e| stopped(&paths.root, &err, e))?);
        return Err(err);
    }
    let mut tx = Exchange {
        recovery: recovery.clone(),
        moved: vec![],
        installed_db: false,
        installed_cache: false,
    };
    let result = match tx.install(paths, stage) {
        Ok(new) => {
            *slot = Some(new);
            Ok(())
        }
        Err(err) => {
            tx.rollback(paths).map_err(|e| stopped(&recovery, &err, e))?;
            *slot = Some(DbManager::start_inner(&paths.db_file, false).map_err(|e| stopped(&recovery, &err, e))?);
            Err(err)
        }
    };
    // 只有整代已验证可用才移走恢复标记。单独清理垃圾失败不影响下次启动。
    let retired = paths
        .root
        .join(format!(".restore-retired-{}", uuid::Uuid::new_v4()));
    fs::rename(&recovery, &retired).map_err(|e| {
        AppError::Validation(format!(
            "数据库已重新打开，但清理恢复标记失败，请核对 {}：{e}",
            recovery.display()
        ))
    })?;
    let _ = fs::remove_dir_all(retired);
    result
}
