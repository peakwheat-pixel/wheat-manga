//! 文件夹 / 压缩包 / 零散图片三种来源共用的「收集、修名、排序、去重」与页输入构造。
//! 这三套逻辑原先在 importer.rs 与 importer_scan.rs 里各写一遍，行为容易漂移（压缩包条目名的解码就是一例）。

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use uuid::Uuid;
use zip::ZipArchive;

use crate::db::pool::DbManager;
use crate::db::repo_books::NewPageInput;
use crate::error::{AppError, AppResult};
use crate::media::import_name::{decode_archive_entry_name, try_decode_entry_name};
use crate::media::importer::{is_ignored_archive_entry, is_supported_image, normalize_path_str, webtoon_flag};

/// 单次导入的图片数量上限，文件夹递归扫描与压缩包条目都适用
pub(crate) const MAX_IMPORT_FILES: usize = 20_000;
const MAX_SCAN_DEPTH: usize = 32;
/// 取图片尺寸时每个压缩包条目只读开头的这么多字节
const ARCHIVE_HEAD_BYTES: u64 = 1024 * 64;

fn too_many_images_error() -> AppError {
    AppError::Validation(format!("单次导入的图片超过 {MAX_IMPORT_FILES} 张上限，请拆分成多个文件夹或压缩包后分批导入"))
}

/// 按自然序排序并去重
pub(crate) fn sort_natural_dedup(names: &mut Vec<String>) {
    names.sort_by(|a, b| natord::compare(a, b));
    names.dedup();
}

/// 递归收集文件夹内的图片：深度上限 32、符号链接去重、数量上限，结果按自然序排序
pub(crate) fn collect_folder_images(folder_path: &Path) -> AppResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    if let Ok(canon) = fs::canonicalize(folder_path) {
        visited.insert(canon);
    }
    collect_images_recursive(folder_path, 0, &mut visited, &mut files, MAX_IMPORT_FILES)?;
    files.sort_by(|a, b| natord::compare(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(files)
}

pub(crate) fn collect_images_recursive(
    dir: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
    limit: usize,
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
                    collect_images_recursive(&path, depth + 1, visited, out, limit)?;
                }
            }
        } else if path.is_file() && is_supported_image(&path) {
            if out.len() >= limit {
                return Err(too_many_images_error());
            }
            out.push(path);
        }
    }
    Ok(())
}

/// 压缩包内支持的图片条目 (条目索引, 解码后的名字)，按名字自然序排序，条目数受 MAX_IMPORT_FILES 约束。
/// 记索引而不是只记名字：解码后的名字与 zip 库的内部名字可能不同，按名字取内容会取不到
pub(crate) fn list_archive_images(archive: &mut ZipArchive<File>) -> AppResult<Vec<(usize, String)>> {
    list_archive_images_limited(archive, MAX_IMPORT_FILES)
}

pub(crate) fn list_archive_images_limited(
    archive: &mut ZipArchive<File>,
    limit: usize,
) -> AppResult<Vec<(usize, String)>> {
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = decode_archive_entry_name(entry.name_raw(), entry.name());
        if !is_ignored_archive_entry(&name) && is_supported_image(Path::new(&name)) {
            if out.len() >= limit {
                return Err(too_many_images_error());
            }
            out.push((i, name));
        }
    }
    out.sort_by(|a, b| natord::compare(&a.1, &b.1));
    Ok(out)
}

/// 按 (解码后的) 名字在压缩包里取条目：先按 zip 库自己的名字查（修复前导入的旧书存的是 zip 库的名字），
/// 查不到再逐条解码比对
pub(crate) fn find_archive_entry<'a>(
    archive: &'a mut ZipArchive<File>,
    name: &str,
) -> AppResult<zip::read::ZipFile<'a, File>> {
    // 只取布尔值：把带借用的结果绑定成局部变量的话，借用会一直占着 archive
    if archive.by_name(name).is_ok() {
        return Ok(archive.by_name(name)?);
    }
    for i in 0..archive.len() {
        let matched = {
            let entry = archive.by_index(i)?;
            try_decode_entry_name(entry.name_raw()).is_some_and(|decoded| decoded == name)
        };
        if matched {
            return Ok(archive.by_index(i)?);
        }
    }
    Err(AppError::Validation(format!("压缩包内未找到页面条目: {name}")))
}

fn page_size(size: imagesize::ImageSize) -> (i64, i64) {
    (size.width as i64, size.height as i64)
}

fn new_page(idx: usize, rel_path: String, size: Option<(i64, i64)>) -> NewPageInput {
    let (w, h) = size.unwrap_or((0, 0));
    NewPageInput {
        id: Uuid::new_v4().to_string(),
        page_index: idx as i64,
        rel_path,
        width: w,
        height: h,
        is_webtoon_strip: webtoon_flag(w, h),
    }
}

/// 文件夹来源的页输入：逐张校验来源并确认位于导入目录内，rel_path 为相对导入目录的路径
pub(crate) fn folder_pages(db: &DbManager, folder_path: &Path, files: &[PathBuf]) -> AppResult<Vec<NewPageInput>> {
    let canon_root = fs::canonicalize(folder_path)?;
    let mut pages = Vec::with_capacity(files.len());
    for (idx, file) in files.iter().enumerate() {
        db.paths().check_import_source(file)?;
        if !fs::canonicalize(file)?.starts_with(&canon_root) {
            return Err(AppError::Validation("图片链接越出导入目录".into()));
        }
        let rel = file.strip_prefix(folder_path).unwrap_or(file).to_string_lossy().replace('\\', "/");
        pages.push(new_page(
            idx,
            rel,
            imagesize::size(file).ok().map(page_size).or_else(|| crate::media::jxl_codec::probe_jxl_file(file)),
        ));
    }
    Ok(pages)
}

/// 压缩包来源的页输入：每个条目只读开头一小段取图片尺寸
pub(crate) fn archive_pages(
    archive: &mut ZipArchive<File>,
    entries: &[(usize, String)],
) -> AppResult<Vec<NewPageInput>> {
    let mut pages = Vec::with_capacity(entries.len());
    for (idx, (index, name)) in entries.iter().enumerate() {
        let entry = archive.by_index(*index)?;
        pages.push(new_page(idx, name.clone(), archive_page_size(entry)));
    }
    Ok(pages)
}

pub(super) fn archive_page_size<R: Read>(entry: zip::read::ZipFile<'_, R>) -> Option<(i64, i64)> {
    let mut head = Vec::with_capacity(entry.size().min(ARCHIVE_HEAD_BYTES) as usize);
    let _ = entry.take(ARCHIVE_HEAD_BYTES).read_to_end(&mut head);
    imagesize::blob_size(&head)
        .ok()
        .map(page_size)
        .or_else(|| crate::media::jxl_codec::probe_jxl_dimensions(&head).map(|(w, h)| (w as i64, h as i64)))
}

/// 零散图片来源：过滤出有效图片、规范化路径、自然序排序并去重
pub(crate) fn normalize_image_list(image_paths: &[PathBuf]) -> AppResult<Vec<String>> {
    let mut valid: Vec<String> = image_paths
        .iter()
        .filter(|p| p.is_file() && is_supported_image(p))
        .map(|p| normalize_path_str(p))
        .collect();
    if valid.is_empty() {
        return Err(AppError::Validation("未选择有效的图片文件".to_string()));
    }
    sort_natural_dedup(&mut valid);
    Ok(valid)
}

/// 零散图片合集的指纹 URI（images://<sha256>），由规范化后的路径列表算出
pub(crate) fn image_list_source_uri(valid: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for p in valid {
        hasher.update(p.as_bytes());
        hasher.update(b"\n");
    }
    let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    format!("images://{digest}")
}

pub(crate) fn image_list_pages(db: &DbManager, valid: &[String]) -> AppResult<Vec<NewPageInput>> {
    let mut pages = Vec::with_capacity(valid.len());
    for (idx, abs) in valid.iter().enumerate() {
        db.paths().check_import_source(Path::new(abs))?;
        let p = Path::new(abs);
        pages.push(new_page(
            idx,
            abs.clone(),
            imagesize::size(p).ok().map(page_size).or_else(|| crate::media::jxl_codec::probe_jxl_file(p)),
        ));
    }
    Ok(pages)
}
