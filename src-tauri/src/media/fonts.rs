use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::db::models::FontItem;
use crate::error::{AppError, AppResult};

const MAX_CUSTOM_FONT_BYTES: u64 = 32 * 1024 * 1024;

/// 受控读取外置 fonts/ 目录中的 .ttf/.otf 字体字节，严防路径穿越与符号链接逃逸
pub fn read_custom_font_bytes(
    custom_fonts_dir: &Path,
    filename: &str,
) -> AppResult<(&'static str, Vec<u8>)> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || filename.contains('\0')
        || filename.contains(':')
    {
        return Err(AppError::Validation("非法字体文件名".to_string()));
    }
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => return Err(AppError::Validation("仅支持外置 .ttf 或 .otf 字体".to_string())),
    };
    let root_canon = fs::canonicalize(custom_fonts_dir)
        .map_err(|_| AppError::NotFound("外置字体目录不存在".to_string()))?;
    let target = custom_fonts_dir.join(filename);
    let target_canon = fs::canonicalize(&target)
        .map_err(|_| AppError::NotFound(format!("未找到外置字体: {filename}")))?;
    if !target_canon.starts_with(&root_canon) || !target_canon.is_file() {
        return Err(AppError::Validation("字体路径越界或不是普通文件".to_string()));
    }
    let meta = fs::metadata(&target_canon)?;
    if meta.len() > MAX_CUSTOM_FONT_BYTES {
        return Err(AppError::Validation("外置字体文件体积超出 32MB 上限".to_string()));
    }
    Ok((mime, fs::read(&target_canon)?))
}

/// 扫描外置 fonts/ 目录与系统字体目录（自定义字体优先，不随包分发商业字体）
pub fn scan_all_fonts(custom_fonts_dir: &Path) -> AppResult<Vec<FontItem>> {
    let mut seen = HashSet::new();
    let mut custom = collect_dir_fonts(custom_fonts_dir, "custom", &["ttf", "otf"], &mut seen);
    custom.sort_by(|a, b| natord::compare(&a.name, &b.name));

    let mut system = Vec::new();
    for sys_dir in system_font_dirs() {
        let mut found = collect_dir_fonts(&sys_dir, "system", &["ttf", "otf", "ttc"], &mut seen);
        system.append(&mut found);
    }
    system.sort_by(|a, b| natord::compare(&a.name, &b.name));

    custom.extend(system);
    Ok(custom)
}

pub(crate) fn collect_dir_fonts(
    dir: &Path,
    source: &str,
    allowed_exts: &[&str],
    seen: &mut HashSet<String>,
) -> Vec<FontItem> {
    let mut fonts = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return fonts;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !allowed_exts.contains(&ext.as_str()) {
            continue;
        }
        let filename = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.clone());
        // 系统字体用文件里的族名做 CSS family；同一族名的多个字重靠显示名（族名加子族名）区分
        let (name, display_name) = if source == "system" {
            match crate::media::font_meta::read_font_names(&path) {
                Some(names) => (names.family.clone(), names.display_name()),
                None => (stem.clone(), stem.clone()),
            }
        } else {
            (stem.clone(), stem.clone())
        };
        let dedup_key = format!("{source}:{}", filename.to_ascii_lowercase());
        if !seen.insert(dedup_key) {
            continue;
        }
        fonts.push(FontItem {
            name,
            display_name,
            filename,
            path: path.to_string_lossy().to_string(),
            format: ext,
            source: source.to_string(),
        });
    }
    fonts
}

fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(windir) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(windir).join("Fonts"));
        }
        if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local_app)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
    }
    dirs
}
