use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use rusqlite::{backup::Backup, Connection};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::db::models::BackupEntry;
use crate::db::paths::AppPaths;
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

pub use crate::db::backup_restore::restore_backup;

/// 生成一致性整库快照并打包为 .zip（独立临时文件 + 原子 create_new 占名防并发冲突）
pub fn create_backup(
    db: &DbManager,
    include_clean_cache: bool,
    prefix: &str,
) -> AppResult<BackupEntry> {
    let paths = db.paths().clone();
    fs::create_dir_all(&paths.backups_dir)?;
    let base_stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let uid = Uuid::new_v4();
    let (filename, dest_zip, zip_file) = open_unique_backup_file(&paths.backups_dir, prefix, &base_stamp)?;
    let temp_sqlite = paths.backups_dir.join(format!(".tmp-{base_stamp}-{uid}.sqlite"));

    let dump_res = db.read(|src_conn| {
        let mut dst_conn = Connection::open(&temp_sqlite)?;
        let backup = Backup::new(src_conn, &mut dst_conn)?;
        backup.run_to_completion(128, std::time::Duration::from_millis(20), None)?;
        Ok(())
    });
    if let Err(err) = dump_res {
        drop(zip_file);
        let _ = fs::remove_file(&temp_sqlite);
        let _ = fs::remove_file(&dest_zip);
        return Err(err);
    }

    let write_res = (|| -> AppResult<()> {
        let mut zip = ZipWriter::new(zip_file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("library.sqlite", opts)?;
        let mut sqlite_bytes = Vec::new();
        File::open(&temp_sqlite)?.read_to_end(&mut sqlite_bytes)?;
        zip.write_all(&sqlite_bytes)?;

        let manifest = serde_json::json!({
            "schema_version": 1,
            "created_at": Utc::now().to_rfc3339(),
            "includes_clean_cache": include_clean_cache,
        });
        zip.start_file("manifest.json", opts)?;
        zip.write_all(manifest.to_string().as_bytes())?;

        if include_clean_cache {
            zip.add_directory("cache/clean/", opts)?;
            if paths.clean_cache_dir.exists() {
                append_dir_to_zip(&mut zip, &paths.clean_cache_dir, "cache/clean", opts)?;
            }
        }
        zip.finish()?;
        Ok(())
    })();

    let _ = fs::remove_file(&temp_sqlite);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&dest_zip);
        return Err(err);
    }

    let meta = fs::metadata(&dest_zip)?;
    Ok(BackupEntry {
        filename,
        size_bytes: meta.len(),
        created_at: Utc::now().to_rfc3339(),
    })
}

pub fn list_backups(paths: &AppPaths) -> AppResult<Vec<BackupEntry>> {
    let mut entries = Vec::new();
    if !paths.backups_dir.exists() {
        return Ok(entries);
    }
    for entry in fs::read_dir(&paths.backups_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("zip") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta = entry.metadata()?;
        let modified: DateTime<Utc> = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());
        entries.push(BackupEntry {
            filename: name.to_string(),
            size_bytes: meta.len(),
            created_at: modified.to_rfc3339(),
        });
    }
    entries.sort_by(|a, b| b.filename.cmp(&a.filename));
    Ok(entries)
}

pub(crate) fn validate_backup_filename(filename: &str) -> AppResult<()> {
    if filename.trim().is_empty() || filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return Err(AppError::Validation("非法的备份文件名".to_string()));
    }
    Ok(())
}

pub fn delete_backup(paths: &AppPaths, filename: &str) -> AppResult<()> {
    validate_backup_filename(filename)?;
    let zip_path = paths.backups_dir.join(filename);
    if !zip_path.is_file() {
        return Err(AppError::NotFound("未找到指定的备份文件".to_string()));
    }
    fs::remove_file(zip_path)?;
    Ok(())
}

fn append_dir_to_zip(
    zip: &mut ZipWriter<File>,
    dir: &Path,
    prefix: &str,
    opts: SimpleFileOptions,
) -> AppResult<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let zip_name = format!("{prefix}/{name}");
        if path.is_dir() {
            append_dir_to_zip(zip, &path, &zip_name, opts)?;
        } else if path.is_file() && !name.ends_with(".tmp.png") {
            zip.start_file(zip_name, opts)?;
            let mut f = File::open(&path)?;
            std::io::copy(&mut f, zip)?;
        }
    }
    Ok(())
}

fn open_unique_backup_file(backups_dir: &Path, prefix: &str, stamp: &str) -> AppResult<(String, PathBuf, File)> {
    for idx in 0..1000 {
        let candidate = if idx == 0 {
            format!("{prefix}-{stamp}.zip")
        } else {
            format!("{prefix}-{stamp}-{idx}.zip")
        };
        let path = backups_dir.join(&candidate);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((candidate, path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(AppError::Io(e)),
        }
    }
    let fallback = format!("{prefix}-{stamp}-{}.zip", Uuid::new_v4());
    let path = backups_dir.join(&fallback);
    let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
    Ok((fallback, path, file))
}
