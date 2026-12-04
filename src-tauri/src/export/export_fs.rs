use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use uuid::Uuid;

use crate::db::repo_books::list_pages;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};

fn norm_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let trimmed = s.strip_prefix("//?/").unwrap_or(&s);
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn canonical_with_filename(target: &Path) -> AppResult<PathBuf> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| AppError::Validation("导出路径缺少有效父目录".to_string()))?;
    if !parent.is_dir() {
        return Err(AppError::NotFound(format!("导出目标目录不存在: {}", parent.display())));
    }
    let file_name = target
        .file_name()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| AppError::Validation("导出路径缺少文件名".to_string()))?;
    let canon_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    Ok(canon_parent.join(file_name))
}

/// 规范化并校验导出目标路径：禁止落入应用数据根目录或覆盖原漫画文件
pub fn validate_export_output_path(
    db: &DbManager,
    book_id: &str,
    book_source_type: &str,
    book_source_path: &str,
    output_path: &Path,
) -> AppResult<PathBuf> {
    let canon_target = canonical_with_filename(output_path)?;
    let target_key = norm_key(&canon_target);

    let root_canon = fs::canonicalize(&db.paths().root).unwrap_or_else(|_| db.paths().root.clone());
    let root_key = norm_key(&root_canon);
    if target_key == root_key || target_key.starts_with(&format!("{root_key}/")) {
        return Err(AppError::Validation(
            "导出路径不可位于应用数据目录内（防止覆盖数据库、缓存或配置）".to_string(),
        ));
    }

    if book_source_type != "images" {
        let src_canon = fs::canonicalize(book_source_path).unwrap_or_else(|_| PathBuf::from(book_source_path));
        if norm_key(&src_canon) == target_key {
            return Err(AppError::Validation("导出路径不可覆盖原始漫画文件".to_string()));
        }
    } else if let Ok(pages) = list_pages(db, book_id) {
        for p in pages {
            let page_canon = fs::canonicalize(&p.rel_path).unwrap_or_else(|_| PathBuf::from(&p.rel_path));
            if norm_key(&page_canon) == target_key {
                return Err(AppError::Validation("导出路径不可覆盖原始散图文件".to_string()));
            }
        }
    }

    Ok(canon_target)
}

/// 安全替换目标文件：若目标已存在则先备份原文件，重命名失败时自动回滚
pub fn safe_replace_file(tmp_path: &Path, dest: &Path) -> AppResult<()> {
    let backup_path = if dest.exists() {
        let fname = dest.file_name().and_then(|s| s.to_str()).unwrap_or("export");
        let bak = dest.with_file_name(format!(".{fname}.nmv2-bak-{}", Uuid::new_v4()));
        fs::rename(dest, &bak)?;
        Some(bak)
    } else {
        None
    };

    if let Err(err) = fs::rename(tmp_path, dest) {
        if let Some(bak) = backup_path {
            let _ = fs::rename(&bak, dest);
        }
        let _ = fs::remove_file(tmp_path);
        return Err(AppError::Io(err));
    }

    if let Some(bak) = backup_path {
        let _ = fs::remove_file(bak);
    }
    Ok(())
}

/// 启动时清理上次异常退出遗留的过期导出临时目录（超过 1 小时）
pub fn cleanup_stale_export_dirs() {
    let Ok(entries) = fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let now = SystemTime::now();
    let max_age = Duration::from_secs(3600);
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.starts_with("nmv2-export-") {
            continue;
        }
        let stale = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|mt| now.duration_since(mt).ok())
            .is_some_and(|age| age >= max_age);
        if stale {
            let _ = fs::remove_dir_all(&path);
        }
    }
}
