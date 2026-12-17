//! 已有书籍批量扫描多话（支持任意层级文件夹与多压缩包/PDF）、双层去重与章节整理预览。

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::db::models::ChapterSummary;
use crate::db::pool::DbManager;
use crate::db::repo_chapters::list_book_chapters;
use crate::error::{AppError, AppResult};
use crate::media::chapter_parse::{
    compare_parsed_chapters, extract_volume_from, parse_chapter_segments, ChapterKind,
    ParsedChapterMeta,
};
use crate::media::import_collect::list_archive_images;
use crate::media::importer::{is_supported_image, normalize_path_str};

const MAX_SCAN_DEPTH: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchChapterCandidate {
    pub source_type: String,
    pub source_path: String,
    pub display_rel: String,
    pub page_count: usize,
    pub kind: ChapterKind,
    pub volume: Option<u32>,
    pub main_num: Option<u32>,
    pub sub_num: Option<u32>,
    pub subtitle: Option<String>,
    pub suggested_title: String,
    pub logical_key: Option<String>,
    /// "new" | "exists_path" | "duplicate_logical"
    pub status: String,
    pub matched_chapter_title: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizeChapterPreview {
    pub chapter_id: String,
    pub current_title: String,
    pub suggested_title: String,
    pub source_path: String,
    pub page_count: i64,
    pub kind: ChapterKind,
    pub volume: Option<u32>,
    pub main_num: Option<u32>,
    pub sub_num: Option<u32>,
    pub subtitle: Option<String>,
    pub from_order: usize,
    pub to_order: usize,
}

pub(crate) fn normalize_path_key(raw: &str) -> String {
    let clean = raw.trim().trim_start_matches(r"\\?\").replace('/', "\\");
    let clean = clean.trim_end_matches('\\');
    if cfg!(windows) { clean.to_ascii_lowercase() } else { clean.to_string() }
}

/// 仅提取叶子名（以及紧邻上一级显式卷/季父目录，避免无关磁盘父目录名污染）
pub(crate) fn path_tail_segments(path: &Path, is_file: bool) -> Vec<String> {
    let mut parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if is_file {
        if let Some(last) = parts.last_mut() {
            if let Some(stem) = Path::new(last).file_stem().and_then(|s| s.to_str()) {
                *last = stem.to_string();
            }
        }
    }
    let Some(leaf) = parts.pop() else { return Vec::new(); };
    let mut out = Vec::new();
    if let Some(parent) = parts.pop() {
        if extract_volume_from(&parent, true).is_some() {
            out.push(parent);
        }
    }
    out.push(leaf);
    out
}

pub(crate) fn parse_existing_chapter(c: &ChapterSummary) -> ParsedChapterMeta {
    let pc = c.page_count.max(0) as usize;
    if c.title.trim() == "根目录" {
        return ParsedChapterMeta {
            kind: ChapterKind::Chapter,
            volume: None,
            main_num: None,
            sub_num: None,
            subtitle: None,
            suggested_title: "根目录".into(),
            logical_key: None,
        };
    }
    let by_title = parse_chapter_segments(&[c.title.as_str()], pc);
    if by_title.logical_key.is_some() {
        return by_title;
    }
    let is_file = matches!(c.source_type.as_str(), "zip" | "cbz" | "pdf");
    let segs = path_tail_segments(Path::new(&c.source_path), is_file);
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let by_path = parse_chapter_segments(&refs, pc);
    if by_path.logical_key.is_some() { by_path } else { by_title }
}

fn file_ext_lower(p: &Path) -> String {
    p.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default()
}

fn count_archive_or_pdf_pages(path: &Path, kind: &str) -> Option<usize> {
    if matches!(kind, "zip" | "cbz") {
        let mut archive = ZipArchive::new(File::open(path).ok()?).ok()?;
        Some(list_archive_images(&mut archive).ok()?.len())
    } else if kind == "pdf" {
        Some(lopdf::Document::load(path).ok()?.get_pages().len())
    } else {
        None
    }
}

struct RawUnit {
    source_type: String,
    source_path: String,
    display_rel: String,
    segments: Vec<String>,
    page_count: usize,
}

fn try_push_file_unit(db: &DbManager, root: Option<&Path>, f: &Path, out: &mut Vec<RawUnit>) -> AppResult<()> {
    let ext = file_ext_lower(f);
    if !matches!(ext.as_str(), "zip" | "cbz" | "pdf") {
        return Ok(());
    }
    db.paths().check_import_source(f)?;
    if let Some(pc) = count_archive_or_pdf_pages(f, &ext).filter(|&n| n > 0) {
        let display_rel = root
            .and_then(|r| f.strip_prefix(r).ok())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| f.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        out.push(RawUnit {
            source_type: ext,
            source_path: normalize_path_str(f),
            display_rel,
            segments: path_tail_segments(f, true),
            page_count: pc,
        });
    }
    Ok(())
}

fn collect_units_from_dir(
    db: &DbManager,
    root: &Path,
    cur: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<RawUnit>,
) -> AppResult<()> {
    if depth > MAX_SCAN_DEPTH {
        return Ok(());
    }
    db.paths().check_import_source(cur)?;
    let Ok(entries) = fs::read_dir(cur) else { return Ok(()); };
    let (mut direct_images, mut subdirs, mut files) = (0usize, Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if p.is_file() {
            if is_supported_image(&p) { direct_images += 1; } else { files.push(p); }
        }
    }
    if direct_images > 0 {
        let rel_str = cur.strip_prefix(root).unwrap_or(cur).to_string_lossy().replace('\\', "/");
        let segs = if rel_str.is_empty() {
            path_tail_segments(cur, false)
        } else {
            let mut v = Vec::new();
            if let Some(rn) = root.file_name().map(|s| s.to_string_lossy().into_owned()) {
                if extract_volume_from(&rn, true).is_some() {
                    v.push(rn);
                }
            }
            v.extend(rel_str.split('/').map(str::to_string));
            v
        };
        let display_rel = if rel_str.is_empty() {
            cur.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "根目录".into())
        } else {
            rel_str
        };
        out.push(RawUnit {
            source_type: "folder".into(),
            source_path: normalize_path_str(cur),
            display_rel,
            segments: segs,
            page_count: direct_images,
        });
    }
    files.sort_by(|a, b| natord::compare(&a.to_string_lossy(), &b.to_string_lossy()));
    for f in files {
        try_push_file_unit(db, Some(root), &f, out)?;
    }
    subdirs.sort_by(|a, b| natord::compare(&a.to_string_lossy(), &b.to_string_lossy()));
    for sub in subdirs {
        if let Ok(canon) = fs::canonicalize(&sub) {
            if visited.insert(canon) {
                collect_units_from_dir(db, root, &sub, depth + 1, visited, out)?;
            }
        }
    }
    Ok(())
}

/// 扫描任意多文件夹/整本根目录/多压缩包，识别卷/话/番外并与目标书籍现有章节双层去重
pub fn scan_chapters_for_book(
    db: &DbManager,
    book_id: String,
    paths: Vec<String>,
) -> AppResult<Vec<BatchChapterCandidate>> {
    if paths.is_empty() {
        return Err(AppError::Validation("请至少选择一个文件夹或归档文件".into()));
    }
    let existing = list_book_chapters(db, &book_id)?;
    let mut existing_paths = HashMap::new();
    let mut existing_keys = HashMap::new();
    for ch in &existing {
        existing_paths.insert(normalize_path_key(&ch.source_path), ch.title.clone());
        if let Some(k) = parse_existing_chapter(ch).logical_key {
            existing_keys.entry(k).or_insert_with(|| ch.title.clone());
        }
    }
    let (mut raw_units, mut visited) = (Vec::new(), HashSet::new());
    for raw_p in &paths {
        let p = Path::new(raw_p);
        db.paths().check_import_source(p)?;
        if p.is_dir() {
            if let Ok(canon) = fs::canonicalize(p) { visited.insert(canon); }
            collect_units_from_dir(db, p, p, 0, &mut visited, &mut raw_units)?;
        } else if p.is_file() {
            try_push_file_unit(db, None, p, &mut raw_units)?;
        }
    }
    let (mut seen_paths, mut batch_keys, mut parsed_rows) = (HashSet::new(), HashMap::new(), Vec::new());
    for u in raw_units {
        let pk = normalize_path_key(&u.source_path);
        if !seen_paths.insert(pk.clone()) { continue; }
        let seg_refs: Vec<&str> = u.segments.iter().map(String::as_str).collect();
        let meta = parse_chapter_segments(&seg_refs, u.page_count);
        let (status, matched, selected) = if let Some(t) = existing_paths.get(&pk) {
            ("exists_path".into(), Some(t.clone()), false)
        } else if let Some(t) = meta.logical_key.as_ref().and_then(|k| existing_keys.get(k)) {
            ("duplicate_logical".into(), Some(t.clone()), false)
        } else if let Some(t) = meta.logical_key.as_ref().and_then(|k| batch_keys.get(k)) {
            ("duplicate_logical".into(), Some(format!("同批重复：{t}")), false)
        } else {
            if let Some(k) = meta.logical_key.as_ref() {
                batch_keys.insert(k.clone(), meta.suggested_title.clone());
            }
            ("new".into(), None, true)
        };
        let cand = BatchChapterCandidate {
            source_type: u.source_type, source_path: u.source_path, display_rel: u.display_rel,
            page_count: u.page_count, kind: meta.kind, volume: meta.volume, main_num: meta.main_num,
            sub_num: meta.sub_num, subtitle: meta.subtitle.clone(), suggested_title: meta.suggested_title.clone(),
            logical_key: meta.logical_key.clone(), status, matched_chapter_title: matched, selected,
        };
        parsed_rows.push((meta, cand));
    }
    parsed_rows.sort_by(|(ma, ca), (mb, cb)| compare_parsed_chapters(ma, &ca.display_rel, mb, &cb.display_rel));
    Ok(parsed_rows.into_iter().map(|(_, c)| c).collect())
}

/// 预览整本书已有章节的规范命名与逻辑排序结果（只读，不落盘）
pub fn preview_organize_book_chapters(db: &DbManager, book_id: String) -> AppResult<Vec<OrganizeChapterPreview>> {
    let chapters = list_book_chapters(db, &book_id)?;
    let mut entries: Vec<(usize, &ChapterSummary, ParsedChapterMeta)> = chapters
        .iter().enumerate().map(|(i, c)| (i, c, parse_existing_chapter(c))).collect();
    let mut sorted_idx: Vec<usize> = (0..entries.len()).collect();
    sorted_idx.sort_by(|&a, &b| compare_parsed_chapters(&entries[a].2, &entries[a].1.title, &entries[b].2, &entries[b].1.title));
    let mut to_pos = vec![0usize; entries.len()];
    for (new_idx, &orig_idx) in sorted_idx.iter().enumerate() { to_pos[orig_idx] = new_idx; }
    entries.sort_by_key(|(i, _, _)| to_pos[*i]);
    Ok(entries.into_iter().map(|(from_order, ch, meta)| OrganizeChapterPreview {
        chapter_id: ch.id.clone(), current_title: ch.title.clone(), suggested_title: meta.suggested_title,
        source_path: ch.source_path.clone(), page_count: ch.page_count, kind: meta.kind, volume: meta.volume,
        main_num: meta.main_num, sub_num: meta.sub_num, subtitle: meta.subtitle,
        from_order, to_order: to_pos[from_order],
    }).collect())
}
