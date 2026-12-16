use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use directories::BaseDirs;

use crate::error::{AppError, AppResult};

/// 新版应用独立数据目录管理（严禁读写旧版 com.newmanga.desktop）
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root: PathBuf,
    pub is_portable: bool,
    pub db_file: PathBuf,
    pub backups_dir: PathBuf,
    pub clean_cache_dir: PathBuf,
    pub thumb_cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub fonts_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    pub(crate) fn resolve_standard_root(data_dir: &Path) -> PathBuf {
        let new_root = data_dir.join("wheat-translator");
        let legacy_root = data_dir.join("NewMangaV2");
        if !new_root.join("library.sqlite").exists() && legacy_root.join("library.sqlite").exists() {
            legacy_root
        } else {
            new_root
        }
    }

    /// 自动探测便携模式（仅认 portable.flag 防误判）或 %APPDATA%\wheat-translator（兼容历史 NewMangaV2）并确保标准子目录存在
    pub fn resolve_default() -> AppResult<Self> {
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                if exe_dir.join("portable.flag").is_file() {
                    return Self::from_root(exe_dir.join("data"), true);
                }
            }
        }

        let base_dirs =
            BaseDirs::new().ok_or_else(|| AppError::Validation("无法获取系统 AppData 目录".to_string()))?;
        Self::from_root(Self::resolve_standard_root(base_dirs.data_dir()), false)
    }

    /// 基于指定根目录初始化标准目录树（亦用于单元测试隔离）
    pub fn from_root(root: PathBuf, is_portable: bool) -> AppResult<Self> {
        let paths = Self {
            db_file: root.join("library.sqlite"),
            backups_dir: root.join("backups"),
            clean_cache_dir: root.join("cache").join("clean"),
            thumb_cache_dir: root.join("cache").join("thumb"),
            models_dir: root.join("models"),
            fonts_dir: root.join("fonts"),
            logs_dir: root.join("logs"),
            root,
            is_portable,
        };
        super::restore_swap::check_startup(&paths)?;
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn ensure_dirs(&self) -> AppResult<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.backups_dir)?;
        fs::create_dir_all(&self.clean_cache_dir)?;
        fs::create_dir_all(&self.thumb_cache_dir)?;
        fs::create_dir_all(&self.fonts_dir)?;
        fs::create_dir_all(&self.logs_dir)?;
        for task in ["detector", "ocr", "inpaint", "upscale"] {
            fs::create_dir_all(self.models_dir.join(task))?;
        }
        Ok(())
    }

    /// 将相对缓存路径安全限定在 clean_cache_dir 内（拦截 ..、绝对路径与盘符相对路径）
    pub fn resolve_clean_image(&self, rel_path: &str) -> Option<PathBuf> {
        let normalized = rel_path.replace('\\', "/");
        if !normalized.starts_with("cache/clean/") {
            return None;
        }
        let rel_path_obj = Path::new(&normalized);
        if rel_path_obj.is_absolute()
            || !rel_path_obj
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }

        let joined = self.root.join(rel_path_obj);
        if joined.exists() {
            let base_canon = fs::canonicalize(&self.clean_cache_dir).ok()?;
            let target_canon = fs::canonicalize(&joined).ok()?;
            if !target_canon.starts_with(&base_canon) {
                return None;
            }
        }
        Some(joined)
    }

    /// 一次性扫描单本书的擦除缓存目录，返回普通文件名集合，避免 `list_pages` 对数千页逐个 stat
    pub fn list_clean_filenames(&self, book_id: &str) -> HashSet<String> {
        let mut names = HashSet::new();
        let Ok(entries) = fs::read_dir(self.clean_cache_dir.join(book_id)) else {
            return names;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|ft| ft.is_file()) {
                if let Some(name) = entry.file_name().to_str() {
                    names.insert(name.to_string());
                }
            }
        }
        names
    }

    /// 判定擦除缓存是否缺失：同书标准路径走 O(1) 内存集合查询，历史或跨目录路径回退原盘检验
    pub fn is_clean_image_missing(
        &self,
        rel_path: &str,
        book_id: &str,
        known_book_files: &HashSet<String>,
    ) -> bool {
        let normalized = rel_path.replace('\\', "/");
        let prefix = format!("cache/clean/{book_id}/");
        if let Some(file_name) = normalized.strip_prefix(&prefix) {
            if !file_name.is_empty() && !file_name.contains('/') && !file_name.contains("..") {
                return !known_book_files.contains(file_name);
            }
        }
        !self.resolve_clean_image(rel_path).is_some_and(|abs| abs.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::AppPaths;
    #[test]
    fn resolve_standard_root_falls_back_to_legacy_only_when_new_missing() {
        let base = std::env::temp_dir().join(format!("wt_paths_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(AppPaths::resolve_standard_root(&base), base.join("wheat-translator"));
        std::fs::create_dir_all(base.join("NewMangaV2")).unwrap();
        std::fs::write(base.join("NewMangaV2").join("library.sqlite"), b"stub").unwrap();
        assert_eq!(AppPaths::resolve_standard_root(&base), base.join("NewMangaV2"));
        std::fs::create_dir_all(base.join("wheat-translator")).unwrap();
        std::fs::write(base.join("wheat-translator").join("library.sqlite"), b"stub").unwrap();
        assert_eq!(AppPaths::resolve_standard_root(&base), base.join("wheat-translator"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
