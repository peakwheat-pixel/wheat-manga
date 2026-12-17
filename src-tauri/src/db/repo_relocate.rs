//! 原文件重定位与批量迁移根路径：只更新只读引用路径，100% 保留译文、气泡与擦除缓存

use std::collections::HashMap;
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};

use crate::db::pool::DbManager;
pub use crate::db::repo_relocate_match::{
    BookSourceHealth, RelocateApplyResult, RelocatePlanItem, RelocatePreview,
};
pub use crate::db::repo_relocate_prefix::{
    apply_migrate_source_prefix, preview_migrate_source_prefix, PrefixMigrateBookPreview,
};
use crate::db::repo_relocate_match::{
    clean_path_str, count_matched_pages, derive_common_parent, is_virtual_uri, norm_cmp,
    replace_path_prefix, verify_source_exists,
};
use crate::error::{AppError, AppResult};

pub(crate) struct BookMetaRow {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) source_type: String,
    pub(crate) source_path: String,
}

pub(crate) struct ChapterRow {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) source_type: String,
    pub(crate) source_path: String,
}

pub(crate) struct PageRelRow {
    pub(crate) id: String,
    pub(crate) chapter_id: Option<String>,
    pub(crate) rel_path: String,
}

pub(crate) fn load_book_bundle(db: &DbManager, book_id: &str) -> AppResult<(BookMetaRow, Vec<ChapterRow>, Vec<PageRelRow>)> {
    db.read(|conn| {
        let book = conn
            .query_row(
                "SELECT id, title, source_type, source_path FROM books WHERE id = ?1",
                params![book_id],
                |r| Ok(BookMetaRow { id: r.get(0)?, title: r.get(1)?, source_type: r.get(2)?, source_path: r.get(3)? }),
            )
            .optional()?
            .ok_or_else(|| AppError::NotFound("目标书籍不存在".to_string()))?;

        let mut c_stmt = conn.prepare(
            "SELECT id, title, source_type, source_path FROM chapters WHERE book_id = ?1 ORDER BY sort_order ASC, created_at ASC",
        )?;
        let chapters = c_stmt
            .query_map(params![book_id], |r| {
                Ok(ChapterRow { id: r.get(0)?, title: r.get(1)?, source_type: r.get(2)?, source_path: r.get(3)? })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut p_stmt = conn.prepare(
            "SELECT id, chapter_id, rel_path FROM pages WHERE book_id = ?1 AND is_trashed = 0 ORDER BY page_index ASC",
        )?;
        let pages = p_stmt
            .query_map(params![book_id], |r| Ok(PageRelRow { id: r.get(0)?, chapter_id: r.get(1)?, rel_path: r.get(2)? }))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((book, chapters, pages))
    })
}

fn check_book_path_conflict(db: &DbManager, exclude_book_id: &str, new_book_path: &str) -> AppResult<Option<String>> {
    if is_virtual_uri(new_book_path) {
        return Ok(None);
    }
    let target = norm_cmp(new_book_path);
    db.read(|conn| {
        let mut stmt = conn.prepare("SELECT id, title, source_path FROM books WHERE id <> ?1")?;
        for row in stmt.query_map(params![exclude_book_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })? {
            let (_, title, path) = row?;
            if !is_virtual_uri(&path) && norm_cmp(&path) == target {
                return Ok(Some(title));
            }
        }
        Ok(None)
    })
}

pub fn inspect_book_sources(db: &DbManager, book_id: &str) -> AppResult<BookSourceHealth> {
    let (book, chapters, pages) = load_book_bundle(db, book_id)?;
    let mut missing_chapter_ids = Vec::new();
    let mut missing_page_count = 0usize;
    let mut pages_by_ch: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
    for p in &pages {
        pages_by_ch.entry(p.chapter_id.as_deref()).or_default().push(p.rel_path.as_str());
    }

    for ch in &chapters {
        let ok = if ch.source_type == "images" {
            let rels = pages_by_ch.get(&Some(ch.id.as_str())).map(Vec::as_slice).unwrap_or(&[]);
            rels.iter().all(|r| Path::new(r).is_file())
        } else {
            verify_source_exists(&ch.source_type, &ch.source_path)
        };
        if !ok {
            missing_chapter_ids.push(ch.id.clone());
            missing_page_count += pages_by_ch.get(&Some(ch.id.as_str())).map_or(0, Vec::len);
        }
    }

    let book_missing = if chapters.is_empty() {
        if book.source_type == "images" {
            let miss = pages.iter().filter(|p| !Path::new(&p.rel_path).is_file()).count();
            missing_page_count = miss;
            miss > 0
        } else {
            let ok = verify_source_exists(&book.source_type, &book.source_path);
            if !ok { missing_page_count = pages.len(); }
            !ok
        }
    } else {
        !missing_chapter_ids.is_empty() || (!is_virtual_uri(&book.source_path) && !verify_source_exists(&book.source_type, &book.source_path))
    };

    let suggested_old_base = if !is_virtual_uri(&book.source_path) {
        book.source_path.clone()
    } else {
        let ch_paths: Vec<String> = chapters.iter().map(|c| c.source_path.clone()).collect();
        derive_common_parent(&ch_paths).unwrap_or_default()
    };

    Ok(BookSourceHealth {
        book_missing,
        missing_chapter_ids,
        missing_page_count,
        book_source_type: book.source_type,
        book_source_path: book.source_path,
        suggested_old_base,
    })
}

pub fn preview_relocate_source(
    db: &DbManager, book_id: &str, chapter_id: Option<&str>, new_path_raw: &str,
) -> AppResult<RelocatePreview> {
    let new_path = clean_path_str(new_path_raw);
    if new_path.is_empty() {
        return Err(AppError::Validation("请先选择新的原文件位置".into()));
    }
    db.paths().check_import_source(Path::new(&new_path))?;

    let (book, chapters, pages) = load_book_bundle(db, book_id)?;
    let mut pages_by_ch: HashMap<Option<&str>, Vec<String>> = HashMap::new();
    for p in &pages {
        pages_by_ch.entry(p.chapter_id.as_deref()).or_default().push(p.rel_path.clone());
    }

    let mut items = Vec::new();
    let old_base_path: String;
    let scope: String;
    let mut new_book_path_opt: Option<String> = None;

    if let Some(cid) = chapter_id {
        scope = "chapter".to_string();
        let ch = chapters.iter().find(|c| c.id == cid)
            .ok_or_else(|| AppError::NotFound("目标章节不存在".into()))?;
        old_base_path = ch.source_path.clone();
        let rels = pages_by_ch.get(&Some(ch.id.as_str())).cloned().unwrap_or_default();
        let (matched, missing_samples) = count_matched_pages(&ch.source_type, &new_path, &rels);
        items.push(RelocatePlanItem {
            chapter_id: Some(ch.id.clone()), chapter_title: ch.title.clone(),
            source_type: ch.source_type.clone(), old_path: ch.source_path.clone(),
            new_path: new_path.clone(), total_pages: rels.len(), matched_pages: matched, missing_samples,
        });
        if chapters.len() == 1 && norm_cmp(&book.source_path) == norm_cmp(&ch.source_path) {
            new_book_path_opt = Some(new_path.clone());
        }
    } else {
        scope = "book".to_string();
        let ch_paths: Vec<String> = chapters.iter().map(|c| c.source_path.clone()).collect();
        old_base_path = if !is_virtual_uri(&book.source_path) {
            book.source_path.clone()
        } else {
            derive_common_parent(&ch_paths).unwrap_or_else(|| book.source_path.clone())
        };
        if !is_virtual_uri(&book.source_path) {
            new_book_path_opt = Some(new_path.clone());
        }
        if chapters.is_empty() {
            let rels: Vec<String> = pages.iter().map(|p| p.rel_path.clone()).collect();
            let (matched, missing_samples) = count_matched_pages(&book.source_type, &new_path, &rels);
            items.push(RelocatePlanItem {
                chapter_id: None, chapter_title: book.title.clone(),
                source_type: book.source_type.clone(), old_path: book.source_path.clone(),
                new_path: new_path.clone(), total_pages: rels.len(), matched_pages: matched, missing_samples,
            });
        } else {
            for ch in &chapters {
                let mapped = if ch.source_type == "images" {
                    Some(new_path.clone())
                } else if chapters.len() == 1 && (norm_cmp(&ch.source_path) == norm_cmp(&old_base_path) || is_virtual_uri(&old_base_path)) {
                    Some(new_path.clone())
                } else {
                    replace_path_prefix(&ch.source_path, &old_base_path, &new_path)
                };
                let Some(next_ch_path) = mapped else { continue };
                let rels = pages_by_ch.get(&Some(ch.id.as_str())).cloned().unwrap_or_default();
                let (matched, missing_samples) = count_matched_pages(&ch.source_type, &next_ch_path, &rels);
                items.push(RelocatePlanItem {
                    chapter_id: Some(ch.id.clone()), chapter_title: ch.title.clone(),
                    source_type: ch.source_type.clone(), old_path: ch.source_path.clone(),
                    new_path: next_ch_path, total_pages: rels.len(), matched_pages: matched, missing_samples,
                });
            }
        }
    }

    let total_pages: usize = items.iter().map(|i| i.total_pages).sum();
    let matched_pages: usize = items.iter().map(|i| i.matched_pages).sum();
    let missing_pages = total_pages.saturating_sub(matched_pages);
    let mut missing_samples = Vec::new();
    for it in &items {
        for s in &it.missing_samples {
            if missing_samples.len() < 5 { missing_samples.push(s.clone()); }
        }
    }
    let conflict_book_title = match new_book_path_opt.as_deref() {
        Some(p) => check_book_path_conflict(db, &book.id, p)?,
        None => None,
    };
    let affected_chapters = items.iter().filter(|i| i.chapter_id.is_some()).count();
    let can_apply = conflict_book_title.is_none() && (total_pages == 0 || matched_pages > 0);

    Ok(RelocatePreview {
        book_id: book.id, scope, old_base_path, new_base_path: new_path,
        total_pages, matched_pages, missing_pages, missing_samples,
        affected_chapters, can_apply, conflict_book_title, items,
    })
}

pub fn apply_relocate_source(
    db: &DbManager, book_id: &str, chapter_id: Option<&str>, new_path_raw: &str,
) -> AppResult<RelocateApplyResult> {
    let _source_guard = db.lock_source_commit();
    let preview = preview_relocate_source(db, book_id, chapter_id, new_path_raw)?;
    if let Some(title) = preview.conflict_book_title {
        return Err(AppError::Validation(format!("新路径已被书架中的《{title}》占用，无法重定位")));
    }
    if !preview.can_apply {
        return Err(AppError::Validation("新位置下未匹配到任何原图片，已取消重定位以防错链".into()));
    }

    let (book, chapters, pages) = load_book_bundle(db, book_id)?;
    let update_book_path = if chapter_id.is_none() && !is_virtual_uri(&book.source_path) {
        Some(preview.new_base_path.clone())
    } else if chapter_id.is_some() && chapters.len() == 1 && norm_cmp(&book.source_path) == norm_cmp(&chapters[0].source_path) {
        Some(preview.new_base_path.clone())
    } else {
        None
    };

    let result = db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let mut updated_books = 0usize;
        let mut updated_chapters = 0usize;
        let mut updated_pages = 0usize;

        if let Some(new_bp) = update_book_path {
            tx.execute("UPDATE books SET source_path = ?1, updated_at = ?2 WHERE id = ?3", params![new_bp, now, book.id])?;
            updated_books = 1;
        }
        for item in &preview.items {
            if let Some(cid) = &item.chapter_id {
                if item.source_type != "images" {
                    tx.execute("UPDATE chapters SET source_path = ?1, updated_at = ?2 WHERE id = ?3", params![item.new_path, now, cid])?;
                    updated_chapters += 1;
                }
            }
            if item.source_type == "images" {
                let root = Path::new(&item.new_path);
                for p in pages.iter().filter(|p| p.chapter_id.as_deref() == item.chapter_id.as_deref()) {
                    if let Some(fname) = Path::new(&p.rel_path).file_name() {
                        let next_rel = root.join(fname);
                        if next_rel.is_file() {
                            let s = next_rel.to_string_lossy().into_owned();
                            tx.execute("UPDATE pages SET rel_path = ?1, updated_at = ?2 WHERE id = ?3", params![s, now, p.id])?;
                            updated_pages += 1;
                        }
                    }
                }
            }
        }
        tx.commit()?;
        Ok(RelocateApplyResult { updated_books, updated_chapters, updated_pages })
    })?;
    db.invalidate_source_overlap();
    Ok(result)
}
