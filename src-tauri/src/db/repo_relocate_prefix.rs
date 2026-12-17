//! 批量迁移根路径前缀（整盘搬家 / 更换盘符专用）：预览匹配率并单事务无损切换

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use crate::db::pool::DbManager;
use crate::db::repo_relocate::{load_book_bundle, BookMetaRow, RelocateApplyResult};
use crate::db::repo_relocate_match::{
    clean_path_str, count_matched_pages, is_virtual_uri, norm_cmp, replace_path_prefix,
};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize)]
pub struct PrefixMigrateBookPreview {
    pub book_id: String,
    pub title: String,
    pub old_path: String,
    pub new_path: String,
    pub total_pages: usize,
    pub matched_pages: usize,
    pub missing_pages: usize,
    pub affected_chapters: usize,
    pub conflict: bool,
}

pub fn preview_migrate_source_prefix(
    db: &DbManager, old_prefix_raw: &str, new_prefix_raw: &str,
) -> AppResult<Vec<PrefixMigrateBookPreview>> {
    let old_prefix = clean_path_str(old_prefix_raw);
    let new_prefix = clean_path_str(new_prefix_raw);
    if old_prefix.is_empty() || new_prefix.is_empty() {
        return Err(AppError::Validation("请同时填写旧根路径和新根路径".into()));
    }
    if norm_cmp(&old_prefix) == norm_cmp(&new_prefix) {
        return Err(AppError::Validation("旧根路径与新根路径相同，无需迁移".into()));
    }
    db.paths().check_import_source(Path::new(&new_prefix))?;

    let all_books: Vec<BookMetaRow> = db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, title, source_type, source_path FROM books WHERE is_quick_workspace = 0 ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(BookMetaRow { id: r.get(0)?, title: r.get(1)?, source_type: r.get(2)?, source_path: r.get(3)? })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    let existing_paths: HashMap<String, String> = all_books
        .iter()
        .filter(|b| !is_virtual_uri(&b.source_path))
        .map(|b| (norm_cmp(&b.source_path), b.id.clone()))
        .collect();

    let mut previews = Vec::new();
    for b in all_books {
        let (_, chapters, pages) = load_book_bundle(db, &b.id)?;
        let new_book_path = replace_path_prefix(&b.source_path, &old_prefix, &new_prefix);
        let mut pages_by_ch: HashMap<Option<&str>, Vec<String>> = HashMap::new();
        for p in &pages {
            pages_by_ch.entry(p.chapter_id.as_deref()).or_default().push(p.rel_path.clone());
        }

        let mut total_pages = 0usize;
        let mut matched_pages = 0usize;
        let mut affected_chapters = 0usize;
        let mut first_old = new_book_path.as_ref().map(|_| b.source_path.clone());
        let mut first_new = new_book_path.clone();

        if chapters.is_empty() {
            if let Some(ref np) = new_book_path {
                let rels: Vec<String> = pages.iter().map(|p| p.rel_path.clone()).collect();
                let (m, _) = count_matched_pages(&b.source_type, np, &rels);
                total_pages += rels.len();
                matched_pages += m;
            } else if b.source_type == "images" {
                let hits: Vec<_> = pages
                    .iter()
                    .filter_map(|p| replace_path_prefix(&p.rel_path, &old_prefix, &new_prefix))
                    .collect();
                if !hits.is_empty() {
                    total_pages += hits.len();
                    matched_pages += hits.iter().filter(|p| Path::new(p).is_file()).count();
                    first_old = Some(old_prefix.clone());
                    first_new = Some(new_prefix.clone());
                }
            }
        } else {
            for ch in &chapters {
                let rels = pages_by_ch.get(&Some(ch.id.as_str())).cloned().unwrap_or_default();
                if let Some(np) = replace_path_prefix(&ch.source_path, &old_prefix, &new_prefix) {
                    let (m, _) = count_matched_pages(&ch.source_type, &np, &rels);
                    total_pages += rels.len();
                    matched_pages += m;
                    affected_chapters += 1;
                    if first_old.is_none() {
                        first_old = Some(ch.source_path.clone());
                        first_new = Some(np);
                    }
                } else if ch.source_type == "images" {
                    let hits: Vec<_> = rels
                        .iter()
                        .filter_map(|r| replace_path_prefix(r, &old_prefix, &new_prefix))
                        .collect();
                    if !hits.is_empty() {
                        total_pages += hits.len();
                        matched_pages += hits.iter().filter(|p| Path::new(p).is_file()).count();
                        affected_chapters += 1;
                        if first_old.is_none() {
                            first_old = Some(old_prefix.clone());
                            first_new = Some(new_prefix.clone());
                        }
                    }
                }
            }
        }

        if first_old.is_none() {
            continue;
        }
        let conflict = new_book_path
            .as_deref()
            .and_then(|np| existing_paths.get(&norm_cmp(np)))
            .is_some_and(|owner| owner != &b.id);
        previews.push(PrefixMigrateBookPreview {
            book_id: b.id,
            title: b.title,
            old_path: first_old.unwrap_or_default(),
            new_path: first_new.unwrap_or_default(),
            total_pages,
            matched_pages,
            missing_pages: total_pages.saturating_sub(matched_pages),
            affected_chapters,
            conflict,
        });
    }
    Ok(previews)
}

pub fn apply_migrate_source_prefix(
    db: &DbManager, old_prefix_raw: &str, new_prefix_raw: &str, book_ids: &[String],
) -> AppResult<RelocateApplyResult> {
    if book_ids.is_empty() {
        return Err(AppError::Validation("请至少勾选一本需要迁移路径的书籍".into()));
    }
    let old_prefix = clean_path_str(old_prefix_raw);
    let new_prefix = clean_path_str(new_prefix_raw);
    db.paths().check_import_source(Path::new(&new_prefix))?;
    let _source_guard = db.lock_source_commit();
    let selected: HashSet<&str> = book_ids.iter().map(String::as_str).collect();
    let previews = preview_migrate_source_prefix(db, &old_prefix, &new_prefix)?;
    for p in &previews {
        if selected.contains(p.book_id.as_str()) && p.conflict {
            return Err(AppError::Validation(format!("《{}》的新路径与书架中已有书籍冲突", p.title)));
        }
    }

    let ids_owned: Vec<String> = book_ids.to_vec();
    let result = db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let mut updated_books = 0usize;
        let mut updated_chapters = 0usize;
        let mut updated_pages = 0usize;
        for bid in &ids_owned {
            let b_path: Option<String> = tx
                .query_row("SELECT source_path FROM books WHERE id = ?1", params![bid], |r| r.get(0))
                .optional()?;
            if let Some(bp) = b_path.and_then(|p| replace_path_prefix(&p, &old_prefix, &new_prefix)) {
                tx.execute("UPDATE books SET source_path = ?1, updated_at = ?2 WHERE id = ?3", params![bp, now, bid])?;
                updated_books += 1;
            }
            let chapters: Vec<(String, String)> = {
                let mut stmt = tx.prepare("SELECT id, source_path FROM chapters WHERE book_id = ?1")?;
                let rows = stmt.query_map(params![bid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for (cid, cp) in chapters {
                if let Some(np) = replace_path_prefix(&cp, &old_prefix, &new_prefix) {
                    tx.execute("UPDATE chapters SET source_path = ?1, updated_at = ?2 WHERE id = ?3", params![np, now, cid])?;
                    updated_chapters += 1;
                }
            }
            let img_pages: Vec<(String, String)> = {
                let mut stmt = tx.prepare(
                    "SELECT p.id, p.rel_path FROM pages p
                     JOIN books b ON b.id = p.book_id
                     LEFT JOIN chapters c ON c.id = p.chapter_id
                     WHERE p.book_id = ?1 AND COALESCE(c.source_type, b.source_type) = 'images'",
                )?;
                let rows = stmt.query_map(params![bid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for (pid, rp) in img_pages {
                if let Some(np) = replace_path_prefix(&rp, &old_prefix, &new_prefix) {
                    tx.execute("UPDATE pages SET rel_path = ?1, updated_at = ?2 WHERE id = ?3", params![np, now, pid])?;
                    updated_pages += 1;
                }
            }
        }
        tx.commit()?;
        Ok(RelocateApplyResult { updated_books, updated_chapters, updated_pages })
    })?;
    db.invalidate_source_overlap();
    Ok(result)
}
