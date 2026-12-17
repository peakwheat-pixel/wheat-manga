use std::fs::File;
use std::path::{Path, PathBuf};

use uuid::Uuid;
use zip::ZipArchive;

use crate::db::models::{BookSummary, ChapterSummary};
use crate::db::pool::DbManager;
use crate::db::repo_books::{get_book_summary, NewPageInput};
use crate::db::repo_chapters::{insert_scanned_chapter, NewChapterInput};
use crate::error::{AppError, AppResult};
use crate::media::import_collect::{
    archive_pages, collect_folder_images, folder_pages, image_list_pages, image_list_source_uri,
    list_archive_images, normalize_image_list,
};
use crate::media::importer::{import_archive, import_folder, import_images, import_pdf, is_supported_image, normalize_path_str};
use crate::media::importer_pdf::scan_pdf_source;

fn scan_folder_source(db: &DbManager, folder_path: &Path) -> AppResult<(String, String, Vec<NewPageInput>)> {
    db.paths().check_import_source(folder_path)?;
    if !folder_path.is_dir() {
        return Err(AppError::Validation("所选路径不是有效文件夹".to_string()));
    }
    let files = collect_folder_images(folder_path)?;
    if files.is_empty() {
        return Err(AppError::Validation("文件夹内未找到支持的图片文件".to_string()));
    }
    let pages = folder_pages(db, folder_path, &files)?;
    let title = folder_path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "未命名章节".to_string());
    Ok((title, normalize_path_str(folder_path), pages))
}

pub(crate) fn scan_archive_source(db: &DbManager, archive_path: &Path) -> AppResult<(String, String, String, Vec<NewPageInput>)> {
    db.paths().check_import_source(archive_path)?;
    if !archive_path.is_file() {
        return Err(AppError::Validation("所选压缩包不存在".to_string()));
    }
    let ext = archive_path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    let stype = if ext == "cbz" { "cbz" } else { "zip" };

    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let entries = list_archive_images(&mut archive)?;
    if entries.is_empty() {
        return Err(AppError::Validation("压缩包内未找到支持的图片条目".to_string()));
    }
    let pages = archive_pages(&mut archive, &entries)?;
    let title = archive_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "未命名压缩包".to_string());
    Ok((stype.to_string(), title, normalize_path_str(archive_path), pages))
}

fn scan_images_source(db: &DbManager, image_paths: &[PathBuf]) -> AppResult<(String, String, Vec<NewPageInput>)> {
    let valid = normalize_image_list(image_paths)?;
    let pages = image_list_pages(db, &valid)?;
    Ok((format!("散图导入 ({} 图)", valid.len()), image_list_source_uri(&valid), pages))
}

pub fn import_chapter_to_book(
    db: &DbManager,
    book_id: String,
    title: String,
    source_type: String,
    paths: Vec<String>,
) -> AppResult<ChapterSummary> {
    let _source_guard = db.lock_source_commit();
    if paths.is_empty() {
        return Err(AppError::Validation("请至少选择一个章节来源路径".to_string()));
    }
    let (resolved_type, default_title, source_path, pages) = match source_type.as_str() {
        "folder" => {
            let (t, sp, ps) = scan_folder_source(db, Path::new(&paths[0]))?;
            ("folder".to_string(), t, sp, ps)
        }
        "zip" | "cbz" => scan_archive_source(db, Path::new(&paths[0]))?,
        "pdf" => {
            let (t, sp, ps) = scan_pdf_source(db, Path::new(&paths[0]))?;
            ("pdf".to_string(), t, sp, ps)
        }
        "images" => {
            let bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let (t, sp, ps) = scan_images_source(db, &bufs)?;
            ("images".to_string(), t, sp, ps)
        }
        other => return Err(AppError::Validation(format!("不支持的章节来源类型: {other}"))),
    };
    let final_title = {
        let t = title.trim();
        if t.is_empty() { default_title } else { t.to_string() }
    };
    insert_scanned_chapter(
        db,
        NewChapterInput {
            id: Uuid::new_v4().to_string(),
            book_id,
            title: final_title,
            source_type: resolved_type,
            source_path,
            pages,
        },
    )
}

fn classify_single_path(p: &Path) -> AppResult<&'static str> {
    if p.is_dir() {
        return Ok("folder");
    }
    if p.is_file() {
        let ext = p.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "zip" | "cbz") {
            return Ok(if ext == "cbz" { "cbz" } else { "zip" });
        }
        if ext == "pdf" {
            return Ok("pdf");
        }
        if is_supported_image(p) {
            return Ok("images");
        }
    }
    Err(AppError::Validation(format!("不支持的拖入路径类型: {}", p.display())))
}

/// 智能分流拖拽路径：支持直接成书或作为新章节追加到指定书籍
pub fn import_dropped_paths(
    db: &DbManager,
    paths: Vec<String>,
    language_hint: String,
    sfx_policy: String,
    target_book_id: Option<String>,
    chapter_title: Option<String>,
) -> AppResult<BookSummary> {
    if paths.is_empty() {
        return Err(AppError::Validation("未检测到有效拖入路径".to_string()));
    }
    let bufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let all_images = bufs.iter().all(|p| p.is_file() && is_supported_image(p));

    if let Some(book_id) = target_book_id.filter(|s| !s.trim().is_empty()) {
        if all_images {
            import_chapter_to_book(db, book_id.clone(), chapter_title.unwrap_or_default(), "images".into(), paths)?;
        } else {
            for (idx, p) in bufs.iter().enumerate() {
                let kind = classify_single_path(p)?;
                let title = if bufs.len() == 1 { chapter_title.clone().unwrap_or_default() } else { String::new() };
                import_chapter_to_book(db, book_id.clone(), title, kind.into(), vec![paths[idx].clone()])?;
            }
        }
        return get_book_summary(db, &book_id)?.ok_or_else(|| AppError::NotFound("目标书籍不存在".to_string()));
    }

    if all_images {
        return import_images(db, &bufs, language_hint, sfx_policy);
    }
    let first = &bufs[0];
    match classify_single_path(first)? {
        "folder" => import_folder(db, first, language_hint, sfx_policy),
        "zip" | "cbz" => import_archive(db, first, language_hint, sfx_policy),
        "pdf" => import_pdf(db, first, language_hint, sfx_policy),
        "images" => import_images(db, &bufs, language_hint, sfx_policy),
        _ => unreachable!(),
    }
}
