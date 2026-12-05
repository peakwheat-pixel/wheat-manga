use super::{
    backup::validate_backup_filename,
    models::RestoreBackupResult,
    pool::DbManager,
    restore_validation::verify_staged_backup_db,
    source_guard::{plain_entry, reserved},
};
use crate::error::{AppError, AppResult};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};
use uuid::Uuid;
use zip::ZipArchive;

const MAX_ENTRIES: usize = 100_000;
const MAX_TOTAL: u64 = 32 * 1024 * 1024 * 1024;

fn invalid() -> AppError {
    AppError::Validation("备份包含非法路径、重复条目或不支持的文件".into())
}
fn oversized() -> AppError {
    AppError::Validation("备份解压大小或条目数超过安全上限".into())
}

pub(super) fn check_or_extract(file: File, stage: Option<&Path>) -> AppResult<bool> {
    let mut zip = ZipArchive::new(file)?;
    if zip.len() > MAX_ENTRIES {
        return Err(oversized());
    }
    let mut seen = HashSet::new();
    let mut remaining = MAX_TOTAL;
    let mut cache = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name().trim_end_matches('/').to_owned();
        if name.len() > 512
            || entry.enclosed_name().is_none()
            || !seen.insert(name.to_ascii_lowercase())
            || name.split('/').any(|s| {
                s.is_empty()
                    || s == "."
                    || s == ".."
                    || s.ends_with([' ', '.'])
                    || reserved(s)
                    || s.contains(['\\', ':', '\0'])
            })
        {
            return Err(invalid());
        }
        if name == "cache" && entry.is_dir() {
            continue;
        }
        let is_cache = name == "cache/clean" || name.starts_with("cache/clean/");
        let dest = stage.map(|dir| dir.join(&name));
        if is_cache {
            cache = true;
        }
        if entry.is_dir() {
            if !is_cache || name.split('/').count() > 4 {
                return Err(invalid());
            }
            if let Some(dest) = dest {
                fs::create_dir_all(dest)?;
            }
            continue;
        }
        let limit = match name.as_str() {
            "manifest.json" => 64 * 1024,
            "library.sqlite" => 4 * 1024 * 1024 * 1024u64,
            _ if is_cache && name.ends_with(".png") && name.split('/').count() <= 4 => 512 * 1024 * 1024,
            _ => return Err(invalid()),
        };
        let allowed = remaining.min(limit);
        if entry.size() > allowed {
            return Err(oversized());
        }
        let Some(dest) = dest else {
            remaining -= entry.size();
            continue;
        };
        fs::create_dir_all(dest.parent().ok_or_else(invalid)?)?;
        let mut out = File::create_new(&dest)?;
        let actual = io::copy(&mut (&mut entry).take(allowed + 1), &mut out)?;
        if actual > allowed || actual != entry.size() {
            return Err(oversized());
        }
        remaining -= actual;
    }
    if !seen.contains("library.sqlite") || stage.is_some_and(|dir| !dir.join("library.sqlite").is_file()) {
        return Err(AppError::Validation("备份包缺少 library.sqlite".into()));
    }
    Ok(cache)
}

/// 仅供本地已确认来源的调用方使用。IPC 默认走未授权入口。
#[cfg(test)]
pub fn restore_backup(db: &DbManager, filename: &str) -> AppResult<RestoreBackupResult> {
    restore(db, filename, super::restore_swap::Trust::Local)
}

pub fn restore_backup_with_trust(
    db: &DbManager,
    filename: &str,
    trust_sources: Option<String>,
) -> AppResult<RestoreBackupResult> {
    restore(db, filename, super::restore_swap::Trust::Confirmed(trust_sources))
}

fn restore(
    db: &DbManager,
    filename: &str,
    trust_sources: super::restore_swap::Trust,
) -> AppResult<RestoreBackupResult> {
    validate_backup_filename(filename)?;
    let paths = db.paths();
    plain_entry(&paths.backups_dir)?;
    let zip_path = paths.backups_dir.join(filename);
    plain_entry(&zip_path)?;
    if !zip_path.is_file() {
        return Err(AppError::NotFound("未找到指定的备份文件".into()));
    }
    let stage = paths
        .backups_dir
        .join(format!(".restore-stage-{}", Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| {
        let cache = check_or_extract(File::open(&zip_path)?, Some(&stage))?;
        verify_staged_backup_db(&stage.join("library.sqlite"), &stage.join("manifest.json"), cache)?;
        // 无缓存包也换入空目录，避免误用本机同 ID 的另一代精修。
        fs::create_dir_all(stage.join("cache/clean"))?;
        db.replace_staged(&stage, trust_sources)?;
        Ok(RestoreBackupResult {
            db_restored: true,
            cache_restored: cache,
            warning: (!cache).then(|| {
                "数据库已恢复。备份未含底图，缺失页面将显示原图。原库和原底图已保存至 pre-restore 备份。".into()
            }),
        })
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}
