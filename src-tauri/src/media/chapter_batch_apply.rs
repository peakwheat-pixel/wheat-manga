//! 批量导入多话到已有书籍（含自动按卷/话插队排序）以及一键应用章节整理方案。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::pool::DbManager;
use crate::db::repo_books::NewPageInput;
use crate::db::repo_chapters::{list_book_chapters, reindex_book_pages_tx};
use crate::db::repo_reading_order::{remap_reading_state, visible_pages, OrderChange};
use crate::error::{AppError, AppResult};
use crate::media::chapter_batch_scan::{normalize_path_key, parse_existing_chapter};
use crate::media::chapter_parse::compare_parsed_chapters;
use crate::media::import_collect::{folder_pages, MAX_IMPORT_FILES};
use crate::media::importer::{is_supported_image, normalize_path_str};
use crate::media::importer_pdf::scan_pdf_source;
use crate::media::importer_scan::scan_archive_source;

#[derive(Debug, Clone, Deserialize)]
pub struct BatchChapterImportItem {
    pub source_type: String,
    pub source_path: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchChapterImportResult {
    pub imported_count: usize,
    pub imported_pages: usize,
    pub skipped_existing: usize,
    pub failures: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OrganizeChapterApplyItem {
    pub chapter_id: String,
    pub title: String,
}

/// 仅收集当前目录下的直属图片（不递归子目录，避免根图+子目录混合结构重复收集子话图片）
fn collect_direct_folder_images(folder_path: &Path) -> AppResult<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder_path)?.flatten() {
        let p = entry.path();
        if p.is_file() && is_supported_image(&p) {
            if files.len() >= MAX_IMPORT_FILES {
                return Err(AppError::Validation(format!("单章图片超过 {MAX_IMPORT_FILES} 张上限")));
            }
            files.push(p);
        }
    }
    files.sort_by(|a, b| natord::compare(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(files)
}

fn scan_one_item(db: &DbManager, item: &BatchChapterImportItem) -> AppResult<(String, String, Vec<NewPageInput>)> {
    let p = Path::new(&item.source_path);
    match item.source_type.as_str() {
        "folder" => {
            db.paths().check_import_source(p)?;
            if !p.is_dir() {
                return Err(AppError::Validation(format!("目录不存在：{}", item.source_path)));
            }
            let files = collect_direct_folder_images(p)?;
            if files.is_empty() {
                return Err(AppError::Validation(format!("目录内未找到直属图片：{}", item.source_path)));
            }
            let pages = folder_pages(db, p, &files)?;
            Ok(("folder".into(), normalize_path_str(p), pages))
        }
        "zip" | "cbz" => {
            let (st, _, sp, pages) = scan_archive_source(db, p)?;
            Ok((st, sp, pages))
        }
        "pdf" => {
            let (_, sp, pages) = scan_pdf_source(db, p)?;
            Ok(("pdf".into(), sp, pages))
        }
        other => Err(AppError::Validation(format!("不支持的章节来源类型：{other}"))),
    }
}

/// 批量导入选中的多话到已有书籍，可选导入后按逻辑卷/话顺序自动插队排序并重映射阅读进度
pub fn batch_import_chapters_to_book(
    db: &DbManager,
    book_id: String,
    items: Vec<BatchChapterImportItem>,
    auto_sort: bool,
) -> AppResult<BatchChapterImportResult> {
    if items.is_empty() {
        return Err(AppError::Validation("请至少勾选一个要导入的章节".into()));
    }
    let _source_guard = db.lock_source_commit();
    let existing = list_book_chapters(db, &book_id)?;
    let mut known_paths: HashSet<String> = existing
        .iter()
        .map(|c| normalize_path_key(&c.source_path))
        .collect();

    let mut scanned = Vec::new();
    let mut skipped_existing = 0usize;
    let mut failures = Vec::new();
    for item in items {
        let key = normalize_path_key(&item.source_path);
        if known_paths.contains(&key) {
            skipped_existing += 1;
            continue;
        }
        match scan_one_item(db, &item) {
            Ok((stype, spath, pages)) => {
                known_paths.insert(normalize_path_key(&spath));
                let clean_title = item.title.trim();
                let title = if clean_title.is_empty() {
                    Path::new(&spath)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "未命名章节".into())
                } else {
                    clean_title.to_string()
                };
                scanned.push((title, stype, spath, pages));
            }
            Err(e) => failures.push(format!("{}：{}", item.title, e)),
        }
    }
    if scanned.is_empty() {
        return Ok(BatchChapterImportResult {
            imported_count: 0,
            imported_pages: 0,
            skipped_existing,
            failures,
        });
    }

    let imported_count = scanned.len();
    let imported_pages: usize = scanned.iter().map(|(_, _, _, ps)| ps.len()).sum();
    let bid = book_id.clone();
    db.write(move |conn| {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM books WHERE id = ?1)",
            params![bid],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(AppError::NotFound("目标书籍不存在".into()));
        }
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let before = visible_pages(&tx, &bid)?;
        let mut next_order: i64 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM chapters WHERE book_id = ?1",
            params![bid],
            |r| r.get(0),
        )?;
        let mut base_page_idx: i64 = tx.query_row(
            "SELECT COALESCE(MAX(page_index) + 1, 0) FROM pages WHERE book_id = ?1",
            params![bid],
            |r| r.get(0),
        )?;

        for (title, stype, spath, pages) in scanned {
            let cid = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO chapters (id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![cid, bid, title, next_order, stype, spath, pages.len() as i64, now, now],
            )?;
            next_order += 1;
            let mut stmt = tx.prepare(
                "INSERT INTO pages (id, book_id, chapter_id, page_index, rel_path, width, height, is_webtoon_strip, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (i, p) in pages.iter().enumerate() {
                stmt.execute(params![
                    p.id, bid, cid, base_page_idx + i as i64, p.rel_path,
                    p.width, p.height, i64::from(p.is_webtoon_strip), now
                ])?;
            }
            base_page_idx += pages.len() as i64;
        }

        if auto_sort {
            sort_book_chapters_logically_tx(&tx, &bid, &now)?;
        }
        reindex_book_pages_tx(&tx, &bid)?;
        let after = visible_pages(&tx, &bid)?;
        if before != after && !before.is_empty() {
            remap_reading_state(&tx, &bid, &before, &after, OrderChange::Chapters)?;
        }
        tx.commit()?;
        Ok(())
    })?;
    db.invalidate_source_overlap();

    Ok(BatchChapterImportResult {
        imported_count,
        imported_pages,
        skipped_existing,
        failures,
    })
}

/// 在事务内按章节解析后的逻辑编号重排整书章节 `sort_order`
pub(crate) fn sort_book_chapters_logically_tx(
    tx: &rusqlite::Transaction<'_>,
    book_id: &str,
    now: &str,
) -> AppResult<()> {
    let mut rows: Vec<crate::db::models::ChapterSummary> = {
        let mut stmt = tx.prepare(
            "SELECT id, book_id, title, sort_order, source_type, source_path, page_count, created_at, updated_at
             FROM chapters WHERE book_id = ?1 ORDER BY sort_order ASC, created_at ASC",
        )?;
        let iter = stmt.query_map(params![book_id], |r| {
            Ok(crate::db::models::ChapterSummary {
                id: r.get(0)?,
                book_id: r.get(1)?,
                title: r.get(2)?,
                subtitle: None,
                sort_order: r.get(3)?,
                source_type: r.get(4)?,
                source_path: r.get(5)?,
                page_count: r.get(6)?,
                done_count: 0,
                failed_count: 0,
                awaiting_translation: 0,
                first_page_index: None,
                created_at: r.get(7)?,
                updated_at: r.get(8)?,
            })
        })?;
        iter.collect::<Result<Vec<_>, _>>()?
    };
    let metas: HashMap<String, crate::media::chapter_parse::ParsedChapterMeta> = rows
        .iter()
        .map(|c| (c.id.clone(), parse_existing_chapter(c)))
        .collect();
    rows.sort_by(|a, b| compare_parsed_chapters(&metas[&a.id], &a.title, &metas[&b.id], &b.title));
    let mut upd = tx.prepare("UPDATE chapters SET sort_order = ?1, updated_at = ?2 WHERE id = ?3 AND book_id = ?4")?;
    for (idx, c) in rows.iter().enumerate() {
        upd.execute(params![idx as i64, now, c.id, book_id])?;
    }
    Ok(())
}

/// 应用章节整理预览结果（只改数据库内标题与逻辑顺序，不碰磁盘文件，并安全重映射阅读进度）
pub fn apply_organize_book_chapters(
    db: &DbManager,
    book_id: String,
    items: Vec<OrganizeChapterApplyItem>,
    reorder: bool,
) -> AppResult<usize> {
    if items.is_empty() {
        return Ok(0);
    }
    let _source_guard = db.lock_source_commit();
    db.write(move |conn| {
        let now = Utc::now().to_rfc3339();
        let tx = conn.transaction()?;
        let before = visible_pages(&tx, &book_id)?;
        let mut updated = 0usize;
        {
            let mut stmt = tx.prepare("UPDATE chapters SET title = ?1, updated_at = ?2 WHERE id = ?3 AND book_id = ?4")?;
            for item in &items {
                let clean = item.title.trim();
                if clean.is_empty() {
                    return Err(AppError::Validation("章节标题不能为空".into()));
                }
                updated += stmt.execute(params![clean, now, item.chapter_id, book_id])?;
            }
        }
        if reorder {
            sort_book_chapters_logically_tx(&tx, &book_id, &now)?;
            reindex_book_pages_tx(&tx, &book_id)?;
            let after = visible_pages(&tx, &book_id)?;
            if before != after {
                remap_reading_state(&tx, &book_id, &before, &after, OrderChange::Chapters)?;
            }
        }
        tx.commit()?;
        Ok(updated)
    })
}
