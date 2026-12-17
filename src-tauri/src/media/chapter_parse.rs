//! 智能章节识别、规范化命名（不含副标题拼接）与跨层级逻辑排序。

use std::cmp::Ordering;
use serde::{Deserialize, Serialize};

use super::chapter_parse_tokens::*;

/// 纯数字目录判定为「卷」的默认页数阈值（≥ 80 页按单行本整卷猜测，导入预览中仍可手动切换）
pub const VOLUME_PAGE_THRESHOLD: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChapterKind {
    Chapter,
    Volume,
    Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedChapterMeta {
    pub kind: ChapterKind,
    pub volume: Option<u32>,
    pub main_num: Option<u32>,
    pub sub_num: Option<u32>,
    pub subtitle: Option<String>,
    pub suggested_title: String,
    pub logical_key: Option<String>,
}

pub fn format_decimal(main: u32, sub: Option<u32>) -> String {
    match sub {
        Some(s) if s > 0 => format!("{main}.{s}"),
        _ => main.to_string(),
    }
}

/// 生成纯净的规范章节名（副标题不直接跟在话数后面，由预览界面单独展示）
pub fn format_chapter_title(
    kind: ChapterKind,
    volume: Option<u32>,
    main_num: Option<u32>,
    sub_num: Option<u32>,
    fallback: &str,
) -> String {
    let fb = fallback.trim();
    match kind {
        ChapterKind::Chapter => match (volume, main_num) {
            (Some(v), Some(m)) => format!("第 {v} 卷 第 {} 话", format_decimal(m, sub_num)),
            (None, Some(m)) => format!("第 {} 话", format_decimal(m, sub_num)),
            _ => if fb.is_empty() { "未命名章节".into() } else { fb.to_string() },
        },
        ChapterKind::Volume => match volume.or(main_num) {
            Some(v) => format!("第 {v} 卷"),
            None => if fb.is_empty() { "未命名卷".into() } else { fb.to_string() },
        },
        ChapterKind::Extra => match (volume, main_num) {
            (Some(v), Some(m)) => format!("第 {v} 卷 番外 {}", format_decimal(m, sub_num)),
            (None, Some(m)) => format!("番外 {}", format_decimal(m, sub_num)),
            (Some(v), None) => format!("第 {v} 卷 番外"),
            (None, None) => "番外".into(),
        },
    }
}

pub fn build_logical_key(
    kind: ChapterKind,
    volume: Option<u32>,
    main_num: Option<u32>,
    sub_num: Option<u32>,
) -> Option<String> {
    match kind {
        ChapterKind::Volume => volume.or(main_num).map(|v| format!("vol:{v}")),
        ChapterKind::Chapter => main_num.map(|m| {
            let n = format_decimal(m, sub_num);
            match volume {
                Some(v) => format!("vol:{v}:ch:{n}"),
                None => format!("ch:{n}"),
            }
        }),
        ChapterKind::Extra => main_num.map(|m| {
            let n = format_decimal(m, sub_num);
            match volume {
                Some(v) => format!("vol:{v}:ex:{n}"),
                None => format!("ex:{n}"),
            }
        }),
    }
}

pub(crate) fn extract_volume_from(s: &str, allow_season: bool) -> Option<(u32, (usize, usize))> {
    if let Some(((v, None), span)) = find_cjk_labeled_num(s, &['第', '제'], &['卷', '巻', '册', '冊', '部', '권']) {
        return Some((v, span));
    }
    if let Some(((v, None), span)) = find_en_labeled_num(s, &["volume", "vol"]) {
        return Some((v, span));
    }
    // `卷1` / `卷一` / `单行本1`
    for pref in ["单行本", "單行本", "卷", "巻"] {
        if let Some(pos) = s.find(pref) {
            if let Some(((v, None), end)) = scan_number_at(s, pos + pref.len(), true) {
                return Some((v, (pos, end)));
            }
        }
    }
    if allow_season {
        if let Some(((v, None), span)) = find_cjk_labeled_num(s, &['第'], &['季']) {
            return Some((v, span));
        }
        if let Some(((v, None), span)) = find_en_labeled_num(s, &["season", "s"]) {
            return Some((v, span));
        }
    }
    // 谨慎支持 `V1` / `v02`（避免误把 `ch12_v2` 末尾修订号当成卷号）
    if find_chapter_from(s).is_none() {
        if let Some(((v, None), span)) = find_en_labeled_num(s, &["v"]) {
            return Some((v, span));
        }
    }
    None
}

fn extract_chapter_from(s: &str) -> Option<((u32, Option<u32>), (usize, usize))> {
    find_chapter_from(s)
}

fn find_chapter_from(s: &str) -> Option<((u32, Option<u32>), (usize, usize))> {
    if let Some(hit) = find_cjk_labeled_num(s, &['第', '제'], &['话', '話', '回', '章', '集', '节', '화']) {
        return Some(hit);
    }
    if let Some(hit) = find_en_labeled_num(s, &["chapter", "chap", "episode", "ep", "ch", "#"]) {
        return Some(hit);
    }
    None
}

fn clean_subtitle(leaf: &str, spans: &[(usize, usize)]) -> Option<String> {
    let mut masked = leaf.as_bytes().to_vec();
    for &(st, ed) in spans {
        if st <= ed && ed <= masked.len() && leaf.is_char_boundary(st) && leaf.is_char_boundary(ed) {
            for b in &mut masked[st..ed] {
                *b = b' ';
            }
        }
    }
    let text = String::from_utf8_lossy(&masked);
    let mut s = strip_bracket_tags(&text).replace('_', " ");
    for kw in ["番外编", "番外編", "番外", "外传", "外伝", "特别篇", "特別編", "特典", "附录", "附錄", "后记", "後記", "おまけ", "외전", "특별편"] {
        s = s.replace(kw, " ");
    }
    let trimmed = s
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '·' | '—' | ':' | '：' | '.' | '/' | '~' | '!' | '！'))
        .trim();
    if trimmed.is_empty()
        || trimmed.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        || matches!(trimmed.to_ascii_lowercase().as_str(), "extra" | "special" | "omake" | "bonus" | "ex" | "sp" | "raw" | "final" | "fix" | "end" | "hq" | "hd" | "v2")
    {
        return None;
    }
    Some(trimmed.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// 综合整条相对路径片段（父目录 + 叶子目录/文件名）与页数解析章节元数据
pub fn parse_chapter_segments(segments: &[&str], page_count: usize) -> ParsedChapterMeta {
    let cleaned: Vec<&str> = segments.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    if cleaned.is_empty() {
        return ParsedChapterMeta {
            kind: ChapterKind::Chapter, volume: None, main_num: None, sub_num: None,
            subtitle: None, suggested_title: "根目录".into(), logical_key: None,
        };
    }
    // 跳过末尾无意义外壳目录（如 `Ch01/raw/` -> 取 `Ch01` 为有效叶子）
    let mut leaf_idx = cleaned.len() - 1;
    while leaf_idx > 0 && is_wrapper_segment(cleaned[leaf_idx]) {
        leaf_idx -= 1;
    }
    let leaf = cleaned[leaf_idx];
    let parents = &cleaned[..leaf_idx];

    let mut volume = None;
    let mut parent_extra = false;
    for &p in parents.iter().rev() {
        if has_extra_keyword(p) {
            parent_extra = true;
        }
        if volume.is_none() {
            if let Some((v, _)) = extract_volume_from(p, true) {
                volume = Some(v);
            }
        }
    }

    let is_extra = parent_extra || has_extra_keyword(leaf);
    let mut spans = Vec::new();
    let leaf_vol = extract_volume_from(leaf, false);
    if let Some((v, sp)) = leaf_vol {
        volume = Some(v);
        spans.push(sp);
    }
    let leaf_ch = extract_chapter_from(leaf);
    if let Some((_, sp)) = leaf_ch {
        spans.push(sp);
    }

    let (kind, main_num, sub_num) = if let Some(((m, sub), _)) = leaf_ch {
        (if is_extra { ChapterKind::Extra } else { ChapterKind::Chapter }, Some(m), sub)
    } else if leaf_vol.is_some() && !is_extra {
        (ChapterKind::Volume, None, None)
    } else if let Some(((m, sub), sp)) = find_bare_number(leaf) {
        spans.push(sp);
        if is_extra {
            (ChapterKind::Extra, Some(m), sub)
        } else if volume.is_none() && sub.is_none() && page_count >= VOLUME_PAGE_THRESHOLD {
            volume = Some(m);
            (ChapterKind::Volume, None, None)
        } else {
            (ChapterKind::Chapter, Some(m), sub)
        }
    } else if is_extra {
        (ChapterKind::Extra, None, None)
    } else {
        (ChapterKind::Chapter, None, None)
    };

    let subtitle = clean_subtitle(leaf, &spans);
    let suggested_title = format_chapter_title(kind, volume, main_num, sub_num, leaf);
    let logical_key = build_logical_key(kind, volume, main_num, sub_num);
    ParsedChapterMeta { kind, volume, main_num, sub_num, subtitle, suggested_title, logical_key }
}

/// 逻辑排序键：卷分组 → 正篇/小数番外紧跟正篇 → 整数/无编号番外归卷尾或书尾 → 未识别按自然序
pub fn logical_sort_tuple(m: &ParsedChapterMeta) -> (u8, u32, u8, u32, u32, u8) {
    if let Some(v) = m.volume {
        let (bucket, main, sub, tie) = match m.kind {
            ChapterKind::Volume => (0, 0, 0, 0),
            ChapterKind::Chapter => (1, m.main_num.unwrap_or(u32::MAX), m.sub_num.unwrap_or(0), 0),
            ChapterKind::Extra if m.sub_num.is_some() => (1, m.main_num.unwrap_or(u32::MAX), m.sub_num.unwrap_or(0), 1),
            ChapterKind::Extra => (2, m.main_num.unwrap_or(u32::MAX), 0, 0),
        };
        return (0, v, bucket, main, sub, tie);
    }
    match m.kind {
        ChapterKind::Volume => (0, m.main_num.unwrap_or(u32::MAX), 0, 0, 0, 0),
        ChapterKind::Chapter if m.main_num.is_some() => (1, 0, 0, m.main_num.unwrap(), m.sub_num.unwrap_or(0), 0),
        ChapterKind::Extra if m.sub_num.is_some() && m.main_num.is_some() => (1, 0, 0, m.main_num.unwrap(), m.sub_num.unwrap(), 1),
        ChapterKind::Extra => (2, 0, 0, m.main_num.unwrap_or(u32::MAX), 0, 0),
        ChapterKind::Chapter => (3, 0, 0, u32::MAX, 0, 0),
    }
}

/// 为章节列表派生辅助副标题（仅展示用，不改库表结构；与主标题重复时返回 None）
pub fn derive_chapter_subtitle(title: &str, source_type: &str, source_path: &str, page_count: i64) -> Option<String> {
    let clean_title = title.trim();
    if clean_title == "根目录" { return None; }
    let pc = page_count.max(0) as usize;
    let from_title = parse_chapter_segments(&[clean_title], pc).subtitle;
    let candidate = from_title.or_else(|| {
        if source_path.contains("://") { return None; }
        let p = std::path::Path::new(source_path);
        let raw_leaf = if matches!(source_type, "zip" | "cbz" | "pdf") {
            p.file_stem()?.to_string_lossy().into_owned()
        } else {
            p.file_name()?.to_string_lossy().into_owned()
        };
        parse_chapter_segments(&[raw_leaf.as_str()], pc).subtitle
    })?;
    if candidate.eq_ignore_ascii_case(clean_title) { None } else { Some(candidate) }
}

pub fn compare_parsed_chapters(a: &ParsedChapterMeta, a_fb: &str, b: &ParsedChapterMeta, b_fb: &str) -> Ordering {
    logical_sort_tuple(a)
        .cmp(&logical_sort_tuple(b))
        .then_with(|| natord::compare(a_fb, b_fb))
}
