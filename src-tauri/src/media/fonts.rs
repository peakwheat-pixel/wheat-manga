use std::fs;
use std::path::Path;

use crate::db::models::FontItem;
use crate::error::AppResult;

/// 扫描外置 fonts/ 目录下的自定义 .ttf / .otf 漫画字体
pub fn scan_custom_fonts(fonts_dir: &Path) -> AppResult<Vec<FontItem>> {
    let mut fonts = Vec::new();
    if !fonts_dir.is_dir() {
        return Ok(fonts);
    }

    for entry in fs::read_dir(fonts_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "ttf" | "otf") {
            continue;
        }
        let filename = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.clone());

        fonts.push(FontItem {
            name,
            filename,
            path: path.to_string_lossy().to_string(),
            format: ext,
        });
    }

    fonts.sort_by(|a, b| natord::compare(&a.name, &b.name));
    Ok(fonts)
}
