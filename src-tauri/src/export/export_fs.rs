use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::export::replace::safe_replace_file;
use crate::export::types::ExportTarget;

fn norm_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let trimmed = s.strip_prefix("//?/").unwrap_or(&s);
    if cfg!(windows) { trimmed.to_lowercase() } else { trimmed.to_string() }
}

#[cfg(windows)]
pub(super) fn file_identity_and_links(p: &Path) -> Option<((u64, u64), u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime { low: u32, high: u32 }
    #[repr(C)]
    struct ByHandleFileInformation {
        file_attributes: u32, creation_time: FileTime, last_access_time: FileTime, last_write_time: FileTime,
        volume_serial_number: u32, file_size_high: u32, file_size_low: u32,
        number_of_links: u32, file_index_high: u32, file_index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(h_file: *mut std::ffi::c_void, lp_info: *mut ByHandleFileInformation) -> i32;
    }

    // Windows 需要此标志才能以文件句柄读取文件夹来源的身份。
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let file = OpenOptions::new().read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(p).ok()?;
    let mut info = std::mem::MaybeUninit::<ByHandleFileInformation>::uninit();
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) };
    if ok == 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let vol = info.volume_serial_number as u64;
    let idx = ((info.file_index_high as u64) << 32) | (info.file_index_low as u64);
    Some(((vol, idx), info.number_of_links as u64))
}

#[cfg(unix)]
pub(super) fn file_identity_and_links(p: &Path) -> Option<((u64, u64), u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(p).ok()?;
    Some(((meta.dev(), meta.ino()), meta.nlink()))
}

#[cfg(not(any(windows, unix)))]
pub(super) fn file_identity_and_links(_p: &Path) -> Option<((u64, u64), u64)> {
    None
}

pub(super) fn file_identity(p: &Path) -> Option<(u64, u64)> {
    file_identity_and_links(p).map(|(id, _)| id)
}

pub(super) fn canonical_with_filename(target: &Path) -> AppResult<PathBuf> {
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
    let canon_parent = fs::canonicalize(parent)
        .map_err(|e| AppError::Validation(format!("解析导出目标父目录真实路径失败: {e}")))?;

    match fs::symlink_metadata(target) {
        Ok(_) => {
            if target.is_dir() {
                return Err(AppError::Validation("导出路径不能指向已有目录".to_string()));
            }
            fs::canonicalize(target)
                .map_err(|e| AppError::Validation(format!("解析已存在导出目标真实路径失败（已拒绝覆盖）: {e}")))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(canon_parent.join(file_name)),
        Err(err) => Err(err.into()),
    }
}

fn is_network_path(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(
        p.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

fn matches_protected_source(
    src: &Path,
    target_key: &str,
    target_id: Option<(u64, u64)>,
    target_is_network: bool,
) -> AppResult<bool> {
    // 本机导出目标不可能是远程 UNC 共享原件的别名，跳过离线 NAS 文件系统探测以免阻塞全部本地导出
    if !target_is_network && is_network_path(src) {
        return Ok(norm_key(src) == target_key);
    }
    // `try_exists` 区分「确实不存在」与「无权确认」：后者一律阻止导出（Fail-Closed）
    match src.try_exists() {
        Ok(false) => return Ok(norm_key(src) == target_key),
        Err(e) => {
            return Err(AppError::Validation(format!(
                "无法确认书架原件 {} 是否存在（已阻止导出以防误覆盖）: {e}",
                src.display()
            )));
        }
        Ok(true) => {}
    }
    let canon = fs::canonicalize(src)
        .map_err(|e| AppError::Validation(format!("解析书架原件路径失败（已阻止导出以防误覆盖）: {e}")))?;
    if norm_key(&canon) == target_key {
        return Ok(true);
    }
    // 目标不是既有文件时不可能别名到任何原件；否则两侧物理身份都必须可读且不同才放行
    let Some(tgt) = target_id else {
        return Ok(false);
    };
    let src_id = file_identity(&canon).ok_or_else(|| {
        AppError::Validation(format!(
            "无法读取书架原件 {} 的物理身份（已阻止导出以防误覆盖）",
            canon.display()
        ))
    })?;
    Ok(src_id == tgt)
}

fn resolve_parent_canon(cache: &mut HashMap<PathBuf, Option<String>>, parent: &Path) -> AppResult<Option<String>> {
    if let Some(cached) = cache.get(parent) {
        return Ok(cached.clone());
    }
    let resolved = match parent.try_exists() {
        Ok(false) => None,
        Err(e) => return Err(AppError::Validation(format!("无法确认书架原件目录 {} 是否存在（已阻止导出以防误覆盖）: {e}", parent.display()))),
        Ok(true) => Some(norm_key(&fs::canonicalize(parent).map_err(|e| AppError::Validation(format!("解析书架原件目录失败（已阻止导出以防误覆盖）: {e}")))?)),
    };
    cache.insert(parent.to_path_buf(), resolved.clone());
    Ok(resolved)
}

fn page_matches_protected(
    p: &Path, target_key: &str, target_parent_key: &str, target_id: Option<(u64, u64)>,
    has_hardlinks: bool, target_is_network: bool, parent_cache: &mut HashMap<PathBuf, Option<String>>,
) -> AppResult<bool> {
    // 目标不存在或仅单一硬链接（nlink==1）时，跨目录不可能存在硬链接别名：按唯一父目录规范路径缓存过滤
    if !has_hardlinks {
        if !target_is_network && is_network_path(p) {
            return Ok(norm_key(p) == target_key);
        }
        if let Some(parent) = p.parent() {
            if resolve_parent_canon(parent_cache, parent)?.as_deref() != Some(target_parent_key) {
                return Ok(norm_key(p) == target_key);
            }
        }
    }
    matches_protected_source(p, target_key, target_id, target_is_network)
}

/// 全库原件与数据目录覆盖防护（Fail-Closed：查询、路径解析或文件身份读取失败一律阻止写入，支持身份防别名/硬链接）
pub fn validate_export_output_path(db: &DbManager, output_path: &Path) -> AppResult<PathBuf> {
    let canon_target = canonical_with_filename(output_path)?;
    let target_key = norm_key(&canon_target);
    let target_is_network = is_network_path(&canon_target);
    let target_exists = canon_target
        .try_exists()
        .map_err(|e| AppError::Validation(format!("无法确认导出目标是否已存在（已拒绝覆盖）: {e}")))?;
    let (target_id, has_hardlinks) = if target_exists {
        if !canon_target.is_file() {
            return Err(AppError::Validation("导出目标已存在且不是普通文件（已拒绝覆盖）".to_string()));
        }
        let (id, nlink) = file_identity_and_links(&canon_target).ok_or_else(|| {
            AppError::Validation(format!(
                "无法读取导出目标 {} 的物理身份（已拒绝覆盖）",
                canon_target.display()
            ))
        })?;
        (Some(id), nlink > 1)
    } else {
        (None, false)
    };

    let root_canon = fs::canonicalize(&db.paths().root)
        .map_err(|e| AppError::Validation(format!("解析应用数据目录真实路径失败: {e}")))?;
    let root_key = norm_key(&root_canon);
    if target_key == root_key || target_key.starts_with(&format!("{root_key}/")) {
        return Err(AppError::Validation(
            "导出路径不可位于应用数据目录内（防止覆盖数据库、缓存或配置）".to_string(),
        ));
    }

    let (books, chapters, page_sources) = db.read(|conn| {
        let mut b_stmt = conn.prepare("SELECT source_type, source_path FROM books")?;
        let books = b_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut c_stmt = conn.prepare(
            "SELECT source_type, source_path FROM chapters WHERE source_type IN ('folder', 'zip', 'cbz', 'pdf')",
        )?;
        let chapters = c_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut p_stmt = conn.prepare(
            "SELECT COALESCE(c.source_type, b.source_type),
                    COALESCE(c.source_path, b.source_path),
                    p.rel_path
             FROM pages p
             JOIN books b ON b.id = p.book_id
             LEFT JOIN chapters c ON c.id = p.chapter_id",
        )?;
        let pages = p_stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((books, chapters, pages))
    })?;

    for (src_type, src_path) in books.into_iter().chain(chapters) {
        if matches!(src_type.as_str(), "images" | "collection" | "quick")
            || src_path.starts_with("images://")
            || src_path.starts_with("collection://")
            || src_path.starts_with("quick://")
        {
            continue;
        }
        if matches_protected_source(Path::new(&src_path), &target_key, target_id, target_is_network)? {
            return Err(AppError::Validation(
                "导出路径不可覆盖书架中的原始漫画文件、别名或硬链接".to_string(),
            ));
        }
    }

    // 新建目标文件时不可能存在跨目录硬链接：按唯一父目录做 canonicalize 缓存，保持 Fail-Closed 且避免万次重复 syscall
    let target_parent_key = canon_target.parent().map(norm_key).unwrap_or_default();
    let mut parent_canon_cache: HashMap<PathBuf, Option<String>> = HashMap::new();
    for (src_type, src_path, rel_path) in page_sources {
        let candidate = match src_type.as_str() {
            "folder" => Some(Path::new(&src_path).join(&rel_path)),
            "images" => Some(PathBuf::from(&rel_path)),
            _ => None,
        };
        if let Some(p) = candidate {
            if page_matches_protected(&p, &target_key, &target_parent_key, target_id, has_hardlinks, target_is_network, &mut parent_canon_cache)? {
                return Err(AppError::Validation("导出路径不可覆盖书架中已引用的原始图片文件".to_string()));
            }
        }
    }

    Ok(canon_target)
}

/// 在与导入相同的提交边界锁下复验来源和目标快照，再替换成品。
pub(super) fn commit_export_file(db: &DbManager, tmp_path: &Path, target: &ExportTarget) -> AppResult<()> {
    let _guard = db.lock_source_commit();
    if let Err(err) = target.validate(db) {
        let _ = fs::remove_file(tmp_path);
        return Err(err);
    }
    safe_replace_file(tmp_path, target.path())
}

/// 仅在持有数据目录独占锁的启动阶段调用。绝不扫描系统临时目录。
pub fn cleanup_stale_export_dirs(root: &Path) {
    let dir = root.join("export-staging");
    if !dir.canonicalize().is_ok_and(|p| root.canonicalize().is_ok_and(|r| p == r.join("export-staging"))) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix("nmv2-export-")) else { continue };
        if Uuid::parse_str(id).is_ok() && entry.file_type().is_ok_and(|t| t.is_dir())
            && fs::read_to_string(path.join(".owner")).is_ok_and(|s| s == id) {
            let _ = fs::remove_dir_all(path);
        }
    }
}
