//! 导出按章节分目录 / 分包布局计算与安全命名

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use rusqlite::params;

use crate::db::DbManager;
use crate::error::AppResult;
use crate::export::types::StoredExportPage;

#[derive(Debug, Clone)]
pub(crate) struct ExportChapterMeta {
    pub(crate) id: String,
    pub(crate) title: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ExportChapterMap {
    pub(crate) chapters: Vec<ExportChapterMeta>,
    pub(crate) page_chapter: HashMap<String, Option<String>>,
}

pub(crate) struct ChapterExportGroup<'a> {
    /// 写入单 ZIP / CBZ 或图片目录时的相对子目录名；平铺模式为 None
    pub(crate) folder_name: Option<String>,
    /// 写入每话独立归档时的文件名主干（不含后缀）
    pub(crate) zip_stem: String,
    /// 章节原始标题（供 ComicInfo.xml 使用）
    pub(crate) chapter_title: String,
    /// 章节序号（1-based；整卷平铺或未分章为 None）
    pub(crate) chapter_number: Option<usize>,
    pub(crate) pages: Vec<&'a StoredExportPage>,
}

/// 一次性读取整本书的章节顺序与页面归属，供分话导出使用
pub(crate) fn load_export_chapter_map(db: &DbManager, book_id: &str) -> AppResult<ExportChapterMap> {
    db.read(|conn| {
        let mut c_stmt = conn.prepare(
            "SELECT id, title FROM chapters WHERE book_id = ?1 ORDER BY sort_order ASC, created_at ASC",
        )?;
        let chapters = c_stmt
            .query_map(params![book_id], |r| {
                Ok(ExportChapterMeta { id: r.get(0)?, title: r.get(1)? })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut p_stmt = conn.prepare(
            "SELECT id, chapter_id FROM pages WHERE book_id = ?1 AND is_trashed = 0",
        )?;
        let mut page_chapter = HashMap::new();
        for row in p_stmt.query_map(params![book_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })? {
            let (pid, cid) = row?;
            page_chapter.insert(pid, cid);
        }
        Ok(ExportChapterMap { chapters, page_chapter })
    })
}

fn is_windows_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

pub(crate) fn sanitize_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .take(60)
        .map(|ch| if ch.is_control() || "<>:\"/\\|?*".contains(ch) { '_' } else { ch })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']);
    if trimmed.is_empty() || is_windows_reserved(trimmed) {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn chapter_page_name(index: usize, path: &Path) -> String {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("png");
    format!("{:04}.{ext}", index + 1)
}

/// 将已排序的导出页面组织为平铺单组或按章节分组：
/// - `force_split`: `chapter_zips` 模式即使仅 1 章也产出命名分包；
/// - `split_by_chapter`: 多于 1 个章节时按章节分目录，单话书保持根级整洁不套多余外壳。
pub(crate) fn build_chapter_groups<'a>(
    pages: &'a [StoredExportPage],
    map: &ExportChapterMap,
    split_by_chapter: bool,
    force_split: bool,
) -> Vec<ChapterExportGroup<'a>> {
    if !split_by_chapter && !force_split {
        return vec![ChapterExportGroup {
            folder_name: None,
            zip_stem: "01 - 整卷".to_string(),
            chapter_title: String::new(),
            chapter_number: None,
            pages: pages.iter().collect(),
        }];
    }

    let order_by_id: HashMap<&str, (usize, &str)> = map
        .chapters
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), (i + 1, c.title.as_str())))
        .collect();

    // key: 0 表示未分章，1..=N 表示对应章节顺序
    let mut buckets: BTreeMap<usize, (String, Vec<&'a StoredExportPage>)> = BTreeMap::new();
    for page in pages {
        let cid = map.page_chapter.get(&page.page_id).and_then(|o| o.as_deref());
        let (key, title) = match cid.and_then(|id| order_by_id.get(id)) {
            Some(&(ord, title)) => (ord, title),
            None => (0, "未分章"),
        };
        buckets.entry(key).or_insert_with(|| (title.to_string(), Vec::new())).1.push(page);
    }

    // 普通单归档 / 独立图片导出，若实际仅 1 组则不套多余子目录（兼容单话漫画与既有单章测试）
    if !force_split && buckets.len() <= 1 {
        let single_title = buckets.values().next().map(|(t, _)| t.clone()).unwrap_or_default();
        return vec![ChapterExportGroup {
            folder_name: None,
            zip_stem: "01 - 整卷".to_string(),
            chapter_title: single_title,
            chapter_number: None,
            pages: pages.iter().collect(),
        }];
    }

    let width = if buckets.len() >= 1000 { 4 } else if buckets.len() >= 100 { 3 } else { 2 };
    let mut out = Vec::with_capacity(buckets.len());
    let mut seq = 0usize;
    for (key, (title, group_pages)) in buckets {
        let (num, chapter_number) = if key == 0 {
            (0, None)
        } else {
            seq += 1;
            (seq, Some(seq))
        };
        let safe_title = sanitize_segment(&title, "章节");
        let label = format!("{num:0width$} - {safe_title}");
        out.push(ChapterExportGroup {
            folder_name: Some(label.clone()),
            zip_stem: label,
            chapter_title: title,
            chapter_number,
            pages: group_pages,
        });
    }
    out
}
