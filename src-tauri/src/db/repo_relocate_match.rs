//! 原文件重定位与路径前缀迁移的路径归一化、边界匹配与文件校验工具

use std::collections::HashSet;
use std::fs::File;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use zip::ZipArchive;

use crate::media::import_collect::list_archive_images;
use crate::media::pdf_budget::load_pdf_document;

#[derive(Debug, Clone, Serialize)]
pub struct BookSourceHealth {
    pub book_missing: bool,
    pub missing_chapter_ids: Vec<String>,
    pub missing_page_count: usize,
    pub book_source_type: String,
    pub book_source_path: String,
    pub suggested_old_base: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelocatePlanItem {
    pub chapter_id: Option<String>,
    pub chapter_title: String,
    pub source_type: String,
    pub old_path: String,
    pub new_path: String,
    pub total_pages: usize,
    pub matched_pages: usize,
    pub missing_samples: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelocatePreview {
    pub book_id: String,
    pub scope: String,
    pub old_base_path: String,
    pub new_base_path: String,
    pub total_pages: usize,
    pub matched_pages: usize,
    pub missing_pages: usize,
    pub missing_samples: Vec<String>,
    pub affected_chapters: usize,
    pub can_apply: bool,
    pub conflict_book_title: Option<String>,
    pub items: Vec<RelocatePlanItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelocateApplyResult {
    pub updated_books: usize,
    pub updated_chapters: usize,
    pub updated_pages: usize,
}

const MAX_MISSING_SAMPLES: usize = 5;

pub(crate) fn clean_path_str(raw: &str) -> String {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    let trimmed = trimmed.trim_end_matches(['\\', '/']);
    if cfg!(windows) && trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn norm_cmp(raw: &str) -> String {
    let s = clean_path_str(raw).replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) { s.to_lowercase() } else { s.to_string() }
}

/// 按路径分隔符边界替换前缀：例如 `H:\漫画` 仅匹配 `H:\漫画` 或 `H:\漫画\...`，绝不误匹配 `H:\漫画2`
pub(crate) fn replace_path_prefix(path: &str, old_prefix: &str, new_prefix: &str) -> Option<String> {
    let old_norm = norm_cmp(old_prefix);
    if old_norm.is_empty() {
        return None;
    }
    let path_clean = clean_path_str(path);
    let path_norm = norm_cmp(&path_clean);
    let new_clean = clean_path_str(new_prefix);
    if new_clean.is_empty() {
        return None;
    }

    if path_norm == old_norm {
        return Some(new_clean);
    }
    let with_sep = format!("{old_norm}/");
    if !path_norm.starts_with(&with_sep) {
        return None;
    }

    // 保留原始后缀的大小写，按路径段对齐拼接相对子路径
    let old_clean = clean_path_str(old_prefix);
    let old_parts: Vec<&str> = old_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let path_parts: Vec<&str> = path_clean.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if path_parts.len() <= old_parts.len() {
        return Some(new_clean);
    }
    let mut joined = PathBuf::from(&new_clean);
    for seg in &path_parts[old_parts.len()..] {
        joined.push(seg);
    }
    Some(joined.to_string_lossy().into_owned())
}

/// 计算多个真实磁盘路径的最长公共父目录（供多章节混源书整书重定位使用）
pub(crate) fn derive_common_parent(paths: &[String]) -> Option<String> {
    let valid: Vec<PathBuf> = paths
        .iter()
        .filter(|p| !p.starts_with("collection://") && !p.starts_with("images://") && !p.starts_with("quick://"))
        .map(|p| PathBuf::from(clean_path_str(p)))
        .collect();
    let first = valid.first()?;
    let mut common: Vec<Component<'_>> = first.components().collect();
    for p in &valid[1..] {
        let comps: Vec<Component<'_>> = p.components().collect();
        let mut keep = 0usize;
        while keep < common.len() && keep < comps.len() {
            let a = common[keep].as_os_str().to_string_lossy();
            let b = comps[keep].as_os_str().to_string_lossy();
            let eq = if cfg!(windows) { a.eq_ignore_ascii_case(&b) } else { a == b };
            if !eq { break; }
            keep += 1;
        }
        common.truncate(keep);
        if common.is_empty() {
            return None;
        }
    }
    // 若仅 1 条路径且指向文件（如 zip/pdf），取其父目录；目录或公共祖先直接返回
    let mut out = PathBuf::new();
    for c in common {
        out.push(c.as_os_str());
    }
    let s = clean_path_str(&out.to_string_lossy());
    if s.is_empty() { None } else { Some(s) }
}

pub(crate) fn is_virtual_uri(path: &str) -> bool {
    path.starts_with("images://") || path.starts_with("collection://") || path.starts_with("quick://")
}

pub(crate) fn verify_source_exists(source_type: &str, source_path: &str) -> bool {
    if is_virtual_uri(source_path) || matches!(source_type, "collection" | "quick") {
        return true;
    }
    let p = Path::new(source_path);
    match source_type {
        "folder" => p.is_dir(),
        "zip" | "cbz" | "pdf" => p.is_file(),
        "images" => true,
        _ => p.exists(),
    }
}

/// 核对目标新位置下有多少页能精确匹配到对应图片，返回 (匹配页数, 缺失样例前 5 条)
pub(crate) fn count_matched_pages(
    source_type: &str,
    new_source_path: &str,
    rel_paths: &[String],
) -> (usize, Vec<String>) {
    if rel_paths.is_empty() {
        return (0, Vec::new());
    }
    let mut matched = 0usize;
    let mut missing = Vec::new();
    let push_miss = |missing: &mut Vec<String>, label: String| {
        if missing.len() < MAX_MISSING_SAMPLES {
            missing.push(label);
        }
    };

    match source_type {
        "folder" => {
            let root = Path::new(new_source_path);
            for rel in rel_paths {
                if root.join(rel).is_file() {
                    matched += 1;
                } else {
                    push_miss(&mut missing, rel.clone());
                }
            }
        }
        "images" => {
            let root = Path::new(new_source_path);
            for rel in rel_paths {
                let candidate = if root.is_dir() {
                    Path::new(rel).file_name().map(|n| root.join(n))
                } else {
                    None
                };
                if candidate.as_ref().is_some_and(|p| p.is_file()) {
                    matched += 1;
                } else {
                    push_miss(&mut missing, rel.clone());
                }
            }
        }
        "zip" | "cbz" => {
            let names: HashSet<String> = File::open(new_source_path)
                .ok()
                .and_then(|f| ZipArchive::new(f).ok())
                .and_then(|mut ar| list_archive_images(&mut ar).ok())
                .map(|items| items.into_iter().map(|(_, n)| n).collect())
                .unwrap_or_default();
            for rel in rel_paths {
                if names.contains(rel) {
                    matched += 1;
                } else {
                    push_miss(&mut missing, rel.clone());
                }
            }
        }
        "pdf" => {
            let page_nums: HashSet<u32> = load_pdf_document(Path::new(new_source_path))
                .ok()
                .map(|doc| doc.get_pages().keys().copied().collect())
                .unwrap_or_default();
            for rel in rel_paths {
                let ok = rel
                    .strip_prefix("page:")
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_some_and(|n| page_nums.contains(&n));
                if ok {
                    matched += 1;
                } else {
                    push_miss(&mut missing, rel.clone());
                }
            }
        }
        _ => {}
    }
    (matched, missing)
}
