use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;
use zip::ZipArchive;

use crate::db::models::{BookSummary, ChapterSummary};
use crate::db::pool::DbManager;
use crate::db::repo_books::{get_book_summary, NewPageInput};
use crate::db::repo_chapters::{insert_scanned_chapter, NewChapterInput};
use crate::error::{AppError, AppResult};
use crate::media::importer::{
    collect_images_recursive, import_archive, import_folder, import_images, import_pdf,
    is_ignored_archive_entry, is_supported_image, normalize_path_str, webtoon_flag,
};
use crate::media::importer_pdf::scan_pdf_source;

fn scan_folder_source(db: &DbManager, folder_path: &Path) -> AppResult<(String, String, Vec<NewPageInput>)> {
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

    let canon_root = fs::canonicalize(folder_path)?;
    let mut pages = Vec::with_capacity(files.len());
    for (idx, fp) in files.iter().enumerate() {
        db.paths().check_import_source(fp)?;
        if !fs::canonicalize(fp)?.starts_with(&canon_root) {
            return Err(AppError::Validation("图片链接越出导入目录".into()));
        }
        let rel = fp.strip_prefix(folder_path).unwrap_or(fp).to_string_lossy().replace('\\', "/");
        let (w, h) = imagesize::size(fp).map(|d| (d.width as i64, d.height as i64)).unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: rel,
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }
    let title = folder_path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "未命名章节".to_string());
    Ok((title, norm_root, pages))
}

fn scan_archive_source(db: &DbManager, archive_path: &Path) -> AppResult<(String, String, String, Vec<NewPageInput>)> {
    db.paths().check_import_source(archive_path)?;
    if !archive_path.is_file() {
        return Err(AppError::Validation("所选压缩包不存在".to_string()));
    }
    let ext = archive_path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    let stype = if ext == "cbz" { "cbz" } else { "zip" };

    let mut archive = ZipArchive::new(File::open(archive_path)?)?;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() { continue; }
        let name = entry.name().to_string();
        if !is_ignored_archive_entry(&name) && is_supported_image(Path::new(&name)) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return Err(AppError::Validation("压缩包内未找到支持的图片条目".to_string()));
    }
    names.sort_by(|a, b| natord::compare(a, b));

    let mut pages = Vec::with_capacity(names.len());
    for (idx, name) in names.iter().enumerate() {
        let mut entry = archive.by_name(name)?;
        let mut head = Vec::with_capacity(entry.size().min(1024 * 64) as usize);
        let _ = (&mut entry).take(1024 * 64).read_to_end(&mut head);
        let (w, h) = imagesize::blob_size(&head).map(|d| (d.width as i64, d.height as i64)).unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: name.clone(),
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }
    let title = archive_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "未命名压缩包".to_string());
    Ok((stype.to_string(), title, normalize_path_str(archive_path), pages))
}

fn scan_images_source(db: &DbManager, image_paths: &[PathBuf]) -> AppResult<(String, String, Vec<NewPageInput>)> {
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
    let digest = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let source_uri = format!("images://{digest}");

    let mut pages = Vec::with_capacity(valid.len());
    for (idx, abs) in valid.iter().enumerate() {
        db.paths().check_import_source(Path::new(abs))?;
        let (w, h) = imagesize::size(abs).map(|d| (d.width as i64, d.height as i64)).unwrap_or((0, 0));
        pages.push(NewPageInput {
            id: Uuid::new_v4().to_string(),
            page_index: idx as i64,
            rel_path: abs.clone(),
            width: w,
            height: h,
            is_webtoon_strip: webtoon_flag(w, h),
        });
    }
    let title = format!("散图导入 ({} 图)", valid.len());
    Ok((title, source_uri, pages))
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
