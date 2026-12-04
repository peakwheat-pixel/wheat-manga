use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{backup::Backup, Connection};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::db::models::{BackupEntry, RestoreBackupResult};
use crate::db::paths::AppPaths;
use crate::db::pool::DbManager;
use crate::error::{AppError, AppResult};

/// 生成一致性整库快照并打包为 .zip（可选连同 cache/clean/ 一起备份）
pub fn create_backup(
    db: &DbManager,
    include_clean_cache: bool,
    prefix: &str,
) -> AppResult<BackupEntry> {
    let paths = db.paths().clone();
    let base_stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let (filename, dest_zip) = unique_backup_path(&paths.backups_dir, prefix, &base_stamp);
    let temp_sqlite = paths.backups_dir.join(format!(".tmp-{base_stamp}.sqlite"));

    db.read(|src_conn| {
        let mut dst_conn = Connection::open(&temp_sqlite)?;
        let backup = Backup::new(src_conn, &mut dst_conn)?;
        backup.run_to_completion(128, std::time::Duration::from_millis(20), None)?;
        Ok(())
    })?;

    let write_res = (|| -> AppResult<()> {
        let zip_file = File::create(&dest_zip)?;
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

        if include_clean_cache && paths.clean_cache_dir.exists() {
            append_dir_to_zip(&mut zip, &paths.clean_cache_dir, "cache/clean", opts)?;
        }
        zip.finish()?;
        Ok(())
    })();

    let _ = fs::remove_file(&temp_sqlite);
    write_res?;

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

fn validate_backup_filename(filename: &str) -> AppResult<()> {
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

/// 恢复整库备份：先校验 integrity_check -> 自动留底当前库 -> 停池替换库文件 -> 独立还原缓存
pub fn restore_backup(db: &DbManager, filename: &str) -> AppResult<RestoreBackupResult> {
    validate_backup_filename(filename)?;
    let paths = db.paths().clone();
    let zip_path = paths.backups_dir.join(filename);
    if !zip_path.is_file() {
        return Err(AppError::NotFound("未找到指定的备份文件".to_string()));
    }

    let stamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let stage_dir = paths.backups_dir.join(format!(".restore-stage-{stamp}"));
    fs::create_dir_all(&stage_dir)?;

    let res = (|| -> AppResult<RestoreBackupResult> {
        let mut archive = ZipArchive::new(File::open(&zip_path)?)?;
        let mut extracted_db = false;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            let Some(enclosed) = file.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            let out_path = stage_dir.join(&enclosed);
            if file.is_dir() {
                fs::create_dir_all(&out_path)?;
                continue;
            }
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            std::io::copy(&mut file, &mut out)?;
            if enclosed == Path::new("library.sqlite") {
                extracted_db = true;
            }
        }

        let staged_db = stage_dir.join("library.sqlite");
        if !extracted_db || !staged_db.is_file() {
            return Err(AppError::Validation("备份包缺少 library.sqlite".to_string()));
        }

        // 恢复前强制完整性校验
        let check_conn = Connection::open(&staged_db)?;
        let integrity: String =
            check_conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
        drop(check_conn);
        if integrity.to_lowercase() != "ok" {
            return Err(AppError::Validation(format!(
                "备份库完整性校验失败: {integrity}"
            )));
        }

        // 恢复前自动备份当前库
        let _ = create_backup(db, false, "pre-restore")?;

        // 暂停读写连接并带回滚保护替换 SQLite 文件（保留 .rollback 至 start_inner 成功后由 pool 清理）
        db.replace_database(|p| {
            let mut renamed: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
            for suffix in ["", "-wal", "-shm"] {
                let target = Path::new(&format!("{}{}", p.db_file.display(), suffix)).to_path_buf();
                if target.exists() {
                    let rb = Path::new(&format!("{}{}.rollback", p.db_file.display(), suffix)).to_path_buf();
                    let _ = fs::remove_file(&rb);
                    if let Err(e) = fs::rename(&target, &rb) {
                        for (orig, old_rb) in renamed {
                            let _ = fs::rename(&old_rb, &orig);
                        }
                        return Err(AppError::Io(e));
                    }
                    renamed.push((target, rb));
                }
            }
            if let Err(copy_err) = fs::copy(&staged_db, &p.db_file) {
                let _ = fs::remove_file(&p.db_file);
                for (orig, rb) in renamed {
                    let _ = fs::rename(&rb, &orig);
                }
                return Err(AppError::Io(copy_err));
            }
            Ok(())
        })?;

        // 数据库已切换成功；缓存复制若部分失败则报告告警而非返回 Err，避免前端保留旧书架视图
        let mut cache_restored = true;
        let mut warning = None;
        let staged_cache = stage_dir.join("cache").join("clean");
        if staged_cache.is_dir() {
            let cache_res = (|| -> AppResult<()> {
                if paths.clean_cache_dir.exists() {
                    fs::remove_dir_all(&paths.clean_cache_dir)?;
                }
                copy_dir_recursive(&staged_cache, &paths.clean_cache_dir)
            })();
            if let Err(e) = cache_res {
                cache_restored = false;
                warning = Some(format!("数据库已恢复，但擦除底图缓存部分还原失败: {e}"));
            }
        }
        Ok(RestoreBackupResult { db_restored: true, cache_restored, warning })
    })();

    let _ = fs::remove_dir_all(&stage_dir);
    res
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

fn unique_backup_path(
    backups_dir: &Path,
    prefix: &str,
    stamp: &str,
) -> (String, std::path::PathBuf) {
    let first = format!("{prefix}-{stamp}.zip");
    let first_path = backups_dir.join(&first);
    if !first_path.exists() {
        return (first, first_path);
    }
    for idx in 1..1000 {
        let candidate = format!("{prefix}-{stamp}-{idx}.zip");
        let path = backups_dir.join(&candidate);
        if !path.exists() {
            return (candidate, path);
        }
    }
    (first, first_path)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if src_path.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}
