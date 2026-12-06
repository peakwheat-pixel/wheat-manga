use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;
use zip::ZipArchive;

use crate::db::models::BookSummary;
use crate::db::pool::DbManager;
use crate::db::repo_books::{insert_scanned_book, NewBookInput, NewPageInput};
use crate::error::{AppError, AppResult};

pub use crate::media::importer_pdf::import_pdf;

const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "avif"];

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|ext| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn strip_verbatim_prefix(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    raw.strip_prefix(r"\\?\").unwrap_or(raw).to_string()
}

pub(crate) fn normalize_path_str(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim_prefix(&resolved.to_string_lossy())
}

pub(crate) fn webtoon_flag(w: i64, h: i64) -> bool {
    w > 0 && (h as f64 / w as f64) > 4.0
}

/// 只读导入文件夹（递归扫描支持的图片并按自然序排序）
pub fn import_folder(
    db: &DbManager,
    folder_path: &Path,
    language_hint: String,
    sfx_policy: String,
) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    db.paths().check_import_source(folder_path)?;
    if !folder_path.is_dir() {
        return Err(AppError::Validation("所选路径不是有效文件夹".to_string()));
    }
    let norm_root = normalize_path_str(folder_path);
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(folder_path) {
        visited.insert(canon);
    }
    collect_images_recursive(folder_path, 0, &mut visited, &mut files)?;
    if files.is_empty() {
        return Err(AppError::Validation("文件夹内未找到支持的图片文件".to_string()));
    }

    files.sort_by(|a, b| natord::compare(&a.to_string_lossy(), &b.to_string_lossy()));

    let mut pages = Vec::with_capacity(files.len());
    for (idx, file_path) in files.iter().enumerate() {
        db.paths().check_import_source(file_path)?;
        if !fs::canonicalize(file_path)?.starts_with(fs::canonicalize(folder_path)?) {
            return Err(AppError::Validation("图片链接越出导入目录".into()));
        }
        let rel = file_path
            .strip_prefix(folder_path)
            .unwrap_or(file_path)
            .to_string_lossy()
            .replace('\\', "/");
        let (w, h) = imagesize::size(file_path)
            .map(|d| (d.width as i64, d.height as i64))
            .unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: rel,
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }

    let title = folder_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名文件夹".to_string());

    insert_scanned_book(
        db,
        NewBookInput {
            id: Uuid::new_v4().to_string(),
            title,
            source_type: "folder".to_string(),
            source_path: norm_root,
            language_hint,
            sfx_policy,
            pages,
        },
    )
}

pub(crate) fn is_ignored_archive_entry(name: &str) -> bool {
    let norm = name.replace('\\', "/");
    if norm.split('/').any(|seg| seg == "__MACOSX" || seg == "..") {
        return true;
    }
    Path::new(&norm)
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|fname| fname.starts_with("._"))
}

/// 只读导入 ZIP / CBZ 归档（不解压到磁盘）
pub fn import_archive(
    db: &DbManager,
    archive_path: &Path,
    language_hint: String,
    sfx_policy: String,
) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    db.paths().check_import_source(archive_path)?;
    if !archive_path.is_file() {
        return Err(AppError::Validation("所选压缩包不存在".to_string()));
    }
    let ext = archive_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let source_type = if ext == "cbz" { "cbz" } else { "zip" };

    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let mut entry_names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if !is_ignored_archive_entry(&name) && is_supported_image(Path::new(&name)) {
            entry_names.push(name);
        }
    }
    if entry_names.is_empty() {
        return Err(AppError::Validation("压缩包内未找到支持的图片条目".to_string()));
    }
    entry_names.sort_by(|a, b| natord::compare(a, b));

    let mut pages = Vec::with_capacity(entry_names.len());
    for (idx, name) in entry_names.iter().enumerate() {
        let mut entry = archive.by_name(name)?;
        let mut head = Vec::with_capacity(entry.size().min(1024 * 64) as usize);
        let _ = (&mut entry).take(1024 * 64).read_to_end(&mut head);
        let (w, h) = imagesize::blob_size(&head)
            .map(|d| (d.width as i64, d.height as i64))
            .unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: name.clone(),
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }

    let title = archive_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "未命名压缩包".to_string());

    insert_scanned_book(
        db,
        NewBookInput {
            id: Uuid::new_v4().to_string(),
            title,
            source_type: source_type.to_string(),
            source_path: normalize_path_str(archive_path),
            language_hint,
            sfx_policy,
            pages,
        },
    )
}

/// 只读导入多张零散图片，使用 images://<sha256> 指纹 URI 作为唯一 source_path
pub fn import_images(
    db: &DbManager,
    image_paths: &[PathBuf],
    language_hint: String,
    sfx_policy: String,
) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    let mut valid: Vec<String> = image_paths
        .iter()
        .filter(|p| p.is_file() && is_supported_image(p))
        .map(|p| normalize_path_str(p))
        .collect();
    if valid.is_empty() {
        return Err(AppError::Validation("未选择有效的图片文件".to_string()));
    }
    valid.sort_by(|a, b| natord::compare(a, b));
    valid.dedup();

    let mut hasher = Sha256::new();
    for p in &valid {
        hasher.update(p.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let source_uri = format!("images://{digest}");

    let mut pages = Vec::with_capacity(valid.len());
    for (idx, abs_path) in valid.iter().enumerate() {
        db.paths().check_import_source(Path::new(abs_path))?;
        let (w, h) = imagesize::size(abs_path)
            .map(|d| (d.width as i64, d.height as i64))
            .unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: abs_path.clone(),
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }

    let title = Path::new(&valid[0])
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| format!("{} ({} 图)", s.to_string_lossy(), valid.len()))
        .unwrap_or_else(|| format!("散图合集 ({} 图)", valid.len()));

    insert_scanned_book(
        db,
        NewBookInput {
            id: Uuid::new_v4().to_string(),
            title,
            source_type: "images".to_string(),
            source_path: source_uri,
            language_hint,
            sfx_policy,
            pages,
        },
    )
}

const MAX_SCAN_DEPTH: usize = 32;

pub(crate) fn collect_images_recursive(
    dir: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) -> AppResult<()> {
    if depth > MAX_SCAN_DEPTH {
        return Ok(());
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(canon) = fs::canonicalize(&path) {
                if visited.insert(canon) {
                    collect_images_recursive(&path, depth + 1, visited, out)?;
                }
            }
        } else if path.is_file() && is_supported_image(&path) {
            out.push(path);
        }
    }
    Ok(())
}
