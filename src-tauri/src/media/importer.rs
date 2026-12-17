use std::fs::{self, File};
use std::path::{Path, PathBuf};

use uuid::Uuid;
use zip::ZipArchive;

use crate::db::models::BookSummary;
use crate::db::pool::DbManager;
use crate::db::repo_books::{insert_scanned_book, NewBookInput};
use crate::error::{AppError, AppResult};
use crate::media::import_collect::{
    archive_pages, collect_folder_images, folder_pages, image_list_pages, image_list_source_uri,
    list_archive_images, normalize_image_list,
};

pub use crate::media::importer_pdf::import_pdf;

const IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "avif", "jxl"];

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
    import_folder_with_title(db, folder_path, language_hint, sfx_policy, None)
}

/// 只读导入文件夹，支持指定保留原书名
pub fn import_folder_with_title(
    db: &DbManager,
    folder_path: &Path,
    language_hint: String,
    sfx_policy: String,
    title_override: Option<String>,
) -> AppResult<BookSummary> {
    let _source_guard = db.lock_source_commit();
    db.paths().check_import_source(folder_path)?;
    if !folder_path.is_dir() {
        return Err(AppError::Validation("所选路径不是有效文件夹".to_string()));
    }
    let norm_root = normalize_path_str(folder_path);
    let files = collect_folder_images(folder_path)?;
    if files.is_empty() {
        return Err(AppError::Validation("文件夹内未找到支持的图片文件".to_string()));
    }
    let pages = folder_pages(db, folder_path, &files)?;

    let title = title_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            folder_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "未命名文件夹".to_string())
        });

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
    let entries = list_archive_images(&mut archive)?;
    if entries.is_empty() {
        return Err(AppError::Validation("压缩包内未找到支持的图片条目".to_string()));
    }
    let pages = archive_pages(&mut archive, &entries)?;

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
    let valid = normalize_image_list(image_paths)?;
    let pages = image_list_pages(db, &valid)?;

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
            source_path: image_list_source_uri(&valid),
            language_hint,
            sfx_policy,
            pages,
        },
    )
}
