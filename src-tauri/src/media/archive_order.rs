use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::db::repo_archive_order::{
    apply_page_order, expired_preview, read_order_pages, OrderPage,
};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::archive_order_scan::{inspect, open_source, SortChoice};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ReviewStatus {
    Unchanged,
    Suggested,
    Review,
    Blocked,
}

#[derive(Serialize)]
pub(crate) struct ArchiveOrderSection {
    chapter_id: Option<String>,
    title: String,
    status: ReviewStatus,
    message: Option<String>,
    choices: Vec<OrderChoice>,
}

#[derive(Serialize)]
struct OrderChoice {
    token: String,
    label: &'static str,
    moves: Vec<PageMove>,
}

#[derive(Serialize)]
struct PageMove {
    page_id: String,
    original_name: String,
    sort_name: String,
    from: i64,
    to: i64,
    is_trashed: bool,
}

fn is_archive(page: &OrderPage) -> bool {
    matches!(page.source_type.as_str(), "zip" | "cbz")
}

fn plan_base(book_id: &str, all: &[OrderPage]) -> AppResult<Sha256> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&(book_id, all))?);
    Ok(digest)
}

fn make_choice(base: &Sha256, pages: &[&OrderPage], choice: SortChoice) -> AppResult<OrderChoice> {
    let moves = choice
        .order
        .into_iter()
        .zip(choice.names)
        .enumerate()
        .filter_map(|(dest, (src, sort_name))| {
            let page = pages[src];
            (src != dest).then(|| PageMove {
                page_id: page.id.clone(),
                original_name: page.rel_path.clone(),
                sort_name,
                from: page.index,
                to: pages[dest].index,
                is_trashed: page.is_trashed,
            })
        })
        .collect::<Vec<_>>();
    let mut digest = base.clone();
    digest.update(serde_json::to_vec(&moves)?);
    Ok(OrderChoice {
        token: format!("{:x}", digest.finalize()),
        label: choice.label,
        moves,
    })
}

fn prepare_section(
    db: &DbManager,
    pages: &[&OrderPage],
    mut base: Sha256,
) -> AppResult<(bool, Vec<OrderChoice>, File)> {
    let page = pages.first().ok_or_else(expired_preview)?;
    if !is_archive(page)
        || pages.iter().any(|item| {
            item.source_path != page.source_path || item.source_type != page.source_type
        })
    {
        return Err(expired_preview());
    }
    let path = Path::new(&page.source_path);
    db.paths().check_import_source(path)?;
    let mut file = open_source(path)?;
    let scan = inspect(&mut file, pages)?;
    if scan.choices.is_empty() {
        return Ok((scan.confident, Vec::new(), file));
    }

    // 指纹用于比较预览与提交之间的源文件变化，旧库没有导入时的指纹可比对。
    file.seek(SeekFrom::Start(0))?;
    let mut source = Sha256::new();
    io::copy(&mut file, &mut source)?;
    base.update(source.finalize());
    let choices = scan
        .choices
        .into_iter()
        .map(|choice| make_choice(&base, pages, choice))
        .collect::<AppResult<_>>()?;
    Ok((scan.confident, choices, file))
}

pub(crate) fn preview(db: &DbManager, book_id: &str) -> AppResult<Vec<ArchiveOrderSection>> {
    let all = db.read(|conn| read_order_pages(conn, book_id))?;
    let mut seen = HashSet::new();
    let base = plan_base(book_id, &all)?;
    let mut sections = Vec::new();
    for page in all
        .iter()
        .filter(|page| is_archive(page) && seen.insert(&page.chapter_id))
    {
        let pages: Vec<_> = all
            .iter()
            .filter(|item| item.chapter_id == page.chapter_id)
            .collect();
        let (status, message, choices) = match prepare_section(db, &pages, base.clone()) {
            Ok((_, choices, _)) if choices.is_empty() => (ReviewStatus::Unchanged, None, choices),
            Ok((true, choices, _)) => (ReviewStatus::Suggested, None, choices),
            Ok((false, choices, _)) => (
                ReviewStatus::Review,
                Some("编码给出了不同页序，或现状与旧版排序不同。请根据原图核对。".into()),
                choices,
            ),
            Err(err) => (ReviewStatus::Blocked, Some(err.to_string()), Vec::new()),
        };
        sections.push(ArchiveOrderSection {
            chapter_id: page.chapter_id.clone(),
            title: page
                .chapter_title
                .clone()
                .unwrap_or_else(|| "整卷原始压缩包".into()),
            status,
            message,
            choices,
        });
    }
    Ok(sections)
}

pub(crate) fn apply(
    db: &DbManager,
    book_id: String,
    chapter_id: Option<String>,
    token: &str,
) -> AppResult<usize> {
    let _source_commit = db.lock_source_commit();
    let all = db.read(|conn| read_order_pages(conn, &book_id))?;
    let pages: Vec<_> = all
        .iter()
        .filter(|item| item.chapter_id == chapter_id)
        .collect();
    let (_, choices, source_file) = prepare_section(db, &pages, plan_base(&book_id, &all)?)?;
    let choice = choices
        .into_iter()
        .find(|choice| choice.token == token)
        .ok_or_else(expired_preview)?;
    let new_indices: HashMap<_, _> = choice
        .moves
        .into_iter()
        .map(|change| (change.page_id, change.to))
        .collect();
    let count = apply_page_order(db, book_id, all, new_indices)?;
    drop(source_file);
    Ok(count)
}
