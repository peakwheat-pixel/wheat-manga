//! 文件夹成书按图片所在目录分章。新书和旧版单章书共用同一套分组、排序和页号映射。
use super::{
    repo_chapters::reindex_book_pages_tx,
    repo_reading_order::{remap_reading_state, visible_pages, OrderChange},
    DbManager,
};
use crate::error::{AppError, AppResult};
use rusqlite::{params, Transaction};
use std::{
    collections::HashMap,
    path::{Component, Path},
};
use uuid::Uuid;

fn episode_key(name: &str) -> String {
    let label = name.trim();
    let n = label
        .trim_start_matches(['제', '第'])
        .trim_start()
        .trim_end_matches(['화', '話', '话', '章', '回'])
        .trim_end();
    if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) {
        let digits = n.trim_start_matches('0');
        return if digits.is_empty() {
            "0".into()
        } else {
            digits.into()
        };
    }
    label.to_owned()
}

fn compare_dirs(a: &str, b: &str) -> std::cmp::Ordering {
    let mut left = a.split('/');
    let mut right = b.split('/');
    loop {
        match (left.next(), right.next()) {
            (Some(l), Some(r)) if l == r => continue,
            (Some(l), Some(r)) => {
                return natord::compare(&episode_key(l), &episode_key(r)).then_with(|| l.cmp(r))
            }
            (l, r) => return l.cmp(&r),
        }
    }
}

pub(crate) fn split_tx(
    tx: &Transaction<'_>,
    book: &str,
    first: &str,
    root: &str,
    now: &str,
) -> AppResult<usize> {
    let mut groups = HashMap::<String, Vec<(String, String)>>::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id, rel_path, chapter_id FROM pages WHERE book_id=?1 ORDER BY page_index",
        )?;
        let mut rows = stmt.query([book])?;
        while let Some(row) = rows.next()? {
            let rel: String = row.get(1)?;
            if row.get::<_, Option<String>>(2)?.as_deref() != Some(first)
                || Path::new(&rel)
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(AppError::Validation(
                    "页面来源不属于单一文件夹，不能自动分章".into(),
                ));
            }
            let (dir, file) = rel.rsplit_once('/').unwrap_or(("", &rel));
            groups
                .entry(dir.to_owned())
                .or_default()
                .push((row.get(0)?, file.to_owned()));
        }
    }
    let mut dirs: Vec<_> = groups.into_iter().collect();
    if dirs.len() < 2 {
        return Ok(dirs.len());
    }
    dirs.sort_by(|a, b| compare_dirs(&a.0, &b.0));
    let before = visible_pages(tx, book)?;
    let mut update =
        tx.prepare("UPDATE pages SET chapter_id=?1,rel_path=?2 WHERE id=?3 AND book_id=?4")?;
    for (index, (dir, pages)) in dirs.iter().enumerate() {
        let cid = if index == 0 {
            first.to_owned()
        } else {
            Uuid::new_v4().to_string()
        };
        let title = if dir.is_empty() {
            "根目录".to_owned()
        } else {
            dir.replace('/', " / ")
        };
        let path = if dir.is_empty() {
            root.to_owned()
        } else {
            Path::new(root)
                .join(dir.replace('/', std::path::MAIN_SEPARATOR_STR))
                .to_string_lossy()
                .into_owned()
        };
        if index == 0 {
            tx.execute("UPDATE chapters SET title=?1, source_path=?2, sort_order=0 WHERE id=?3 AND book_id=?4",
                params![title,path,cid,book])?;
        } else {
            tx.execute("INSERT INTO chapters (id,book_id,title,sort_order,source_type,source_path,page_count,created_at,updated_at)
                VALUES (?1,?2,?3,?4,'folder',?5,0,?6,?6)",params![cid,book,title,index as i64,path,now])?;
        }
        for (pid, filename) in pages {
            update.execute(params![cid, filename, pid, book])?;
        }
    }
    drop(update);
    reindex_book_pages_tx(tx, book)?;
    let after = visible_pages(tx, book)?;
    if before != after {
        remap_reading_state(tx, book, &before, &after, OrderChange::ArchivePreview)?;
    }
    Ok(dirs.len())
}

/// 仅重组原有索引。先校验旧书文件引用，再建立数据库快照，不重新生成页面或缓存。
pub fn rebuild(db: &DbManager, book: String) -> AppResult<usize> {
    let _guard = db.lock_source_commit();
    let (root, first) = db.read(|conn| {
        let mut stmt = conn.prepare("SELECT b.source_path,c.id FROM books b JOIN chapters c ON c.book_id=b.id
            WHERE b.id=?1 AND b.source_type='folder' AND c.source_type='folder' AND b.source_path=c.source_path
            AND (SELECT count(*) FROM chapters WHERE book_id=b.id)=1")?;
        let mut rows = stmt.query([&book])?;
        let row = rows.next()?.ok_or_else(||AppError::Validation("仅支持旧版单章文件夹书籍".into()))?;
        Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?))
    })?;
    let paths = db.read(|conn| {
        let mut stmt =
            conn.prepare("SELECT rel_path FROM pages WHERE book_id=?1 ORDER BY page_index")?;
        let rows = stmt.query_map([&book], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    let mut dirs = std::collections::HashSet::new();
    for rel in &paths {
        dirs.insert(rel.rsplit_once('/').map_or("", |p| p.0));
    }
    if dirs.len() < 2 {
        return Err(AppError::Validation(
            "现有页面仅来自一个图片目录，无需分章".into(),
        ));
    }
    for rel in &paths {
        let path = crate::media::reader::resolve_folder_page_path(Path::new(&root), rel).map_err(
            |_| AppError::Validation(format!("找不到原图或路径越界：{rel}，未修改章节")),
        )?;
        db.paths().check_import_source(&path)?;
    }
    db.read(|conn| super::backup::create_snapshot(db.paths(), conn, false, "before-chapters"))?;
    let count=db.write(move |conn| {
        let tx=conn.transaction()?;
        let unchanged:bool=tx.query_row("SELECT count(*)=1 AND min(id)=?2 AND min(source_path)=?3 FROM chapters WHERE book_id=?1",
            params![book,first,root],|r| r.get(0))?;
        if !unchanged {return Err(AppError::Validation("章节已变化，请刷新后重试".into()));}
        let count=split_tx(&tx,&book,&first,&root,&chrono::Utc::now().to_rfc3339())?;
        tx.commit()?;
        Ok(count)
    })?;
    db.invalidate_source_overlap();
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{repo_books::list_pages, repo_chapters::list_book_chapters};
    use crate::media::{importer::import_folder, reader::read_page_raw};
    use std::fs;

    #[test]
    fn nested_episodes_sort_and_resolve_each_identical_filename() {
        let (temp, _, db) = crate::tests_final_audit::tmp_fa("episode-order");
        let root = temp.join("series");
        for (i, dir) in ["10화", "제3화", "2화", "1화"].iter().enumerate() {
            let path = root.join(dir);
            fs::create_dir_all(&path).unwrap();
            for file in ["10.png", "2.png"] {
                image::RgbImage::new(i as u32 + 2, 6)
                    .save(path.join(file))
                    .unwrap();
            }
        }
        fs::create_dir(root.join("empty")).unwrap();
        let b = import_folder(&db, &root, "ko".into(), "skip".into()).unwrap();
        assert_eq!((b.chapter_count, b.page_count), (4, 8));
        let chapters = list_book_chapters(&db, &b.id).unwrap();
        assert_eq!(
            chapters
                .iter()
                .map(|c| c.title.as_str())
                .collect::<Vec<_>>(),
            ["1화", "2화", "제3화", "10화"]
        );
        let pages = list_pages(&db, &b.id).unwrap();
        for (i, p) in pages.iter().enumerate() {
            assert_eq!(p.page_index, i as i64);
            assert_eq!(p.rel_path, if i % 2 == 0 { "2.png" } else { "10.png" });
            assert_eq!(chapters[i / 2].first_page_index, Some((i / 2 * 2) as i64));
            read_page_raw(&db, &p.id).unwrap();
        }
        assert!(rebuild(&db, b.id).is_err());
    }

    #[test]
    fn old_book_rebuild_keeps_page_ids_and_bookmarks() {
        let (temp, _, db) = crate::tests_final_audit::tmp_fa("episode-rebuild");
        let root = temp.join("old");
        fs::create_dir_all(&root).unwrap();
        for f in ["1.png", "2.png", "3.png"] {
            image::RgbImage::new(2, 2).save(root.join(f)).unwrap();
        }
        let book = import_folder(&db, &root, "auto".into(), "skip".into()).unwrap();
        assert_eq!(book.chapter_count, 1);
        let pages = list_pages(&db, &book.id).unwrap();
        for dir in ["10화", "2화"] {
            fs::create_dir(root.join(dir)).unwrap();
            image::RgbImage::new(2, 2)
                .save(root.join(dir).join("page.png"))
                .unwrap();
        }
        db.write(|c|{
            c.execute("UPDATE pages SET rel_path=CASE page_index WHEN 1 THEN '10화/page.png' ELSE '2화/page.png' END,page_locked=1 WHERE page_index>0",[])?;
            c.execute("UPDATE reading_state SET current_page_index=1,bookmarks_json='[1]'",[])?;
            Ok(())
        }).unwrap();
        assert_eq!(rebuild(&db, book.id.clone()).unwrap(), 3);
        let after = list_pages(&db, &book.id).unwrap();
        assert_eq!(after[2].id, pages[1].id);
        assert!(after[2].page_locked);
        db.read(|c| {
            let state: (i64, String) = c.query_row(
                "SELECT current_page_index,bookmarks_json FROM reading_state",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(state, (2, "[2]".into()));
            Ok(())
        })
        .unwrap();
    }
}
