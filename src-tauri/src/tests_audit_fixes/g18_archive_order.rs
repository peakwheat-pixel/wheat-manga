use std::fs::{self, File};
use std::path::Path;

use serde_json::Value;
use zip::ZipArchive;

use super::g6_import::build_legacy_zip;
use crate::db::repo_books::{
    get_book_summary, insert_imported_book, list_pages, NewBookInput, NewPageInput,
};
use crate::db::repo_reading::get_reading_state;
use crate::db::DbManager;
use crate::media::archive_order::{apply, preview};
use crate::media::importer::import_archive;
use crate::media::importer_scan::import_chapter_to_book;
use crate::media::reader::read_page_raw;
use crate::tests_final_audit::{png_bytes, tmp_fa};

const A: &[u8] = b"\x82\xA0.png"; // Shift-JIS「あ」的 CP437 形式是 éá。
const E: &[u8] = b"\x82\xA6.png"; // Shift-JIS「え」的 CP437 形式是 éª，旧版把它排在「あ」之前。

fn sources() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let a = png_bytes(8, 8, [11, 21, 31]);
    let e = png_bytes(8, 8, [41, 51, 61]);
    let zip = build_legacy_zip(&[(A, &a), (E, &e)]);
    (a, e, zip)
}

fn insert_legacy_book(db: &DbManager, path: &Path) -> String {
    let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut rows = (0..archive.len())
        .map(|index| {
            let file = archive.by_index(index).unwrap();
            (format!("page-{index}"), file.name().to_owned())
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| natord::compare(&a.1, &b.1));
    let pages = rows
        .into_iter()
        .enumerate()
        .map(|(index, (id, rel_path))| NewPageInput {
            id,
            rel_path,
            page_index: index as i64,
            width: 8,
            height: 8,
            is_webtoon_strip: false,
        })
        .collect();
    insert_imported_book(
        db,
        NewBookInput {
            id: "original-book".into(),
            title: "旧导入".into(),
            source_type: "cbz".into(),
            source_path: path.to_string_lossy().into_owned(),
            language_hint: "ja".into(),
            sfx_policy: "skip".into(),
            pages,
        },
    )
    .unwrap()
    .id
}

fn first_section(db: &DbManager, book: &str) -> Value {
    serde_json::to_value(preview(db, book).unwrap()).unwrap()[0].clone()
}

fn current_rule(section: &Value) -> (&str, Option<String>) {
    let choice = section["choices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "按当前导入规则")
        .unwrap_or_else(|| panic!("{section}"));
    (
        choice["token"].as_str().unwrap(),
        section["chapter_id"].as_str().map(str::to_owned),
    )
}

#[test]
fn archive_order_repairs_positions_and_preserves_original_page_links() {
    let (root, paths, db) = tmp_fa("g18-order-preserve");
    let (a, e, bytes) = sources();
    let archive = root.join("legacy.cbz");
    fs::write(&archive, &bytes).unwrap();
    let book = insert_legacy_book(&db, &archive);
    let extra = root.join("other-chapter");
    fs::create_dir(&extra).unwrap();
    fs::write(extra.join("01.png"), &a).unwrap();
    import_chapter_to_book(
        &db,
        book.clone(),
        "后续话".into(),
        "folder".into(),
        vec![extra.to_string_lossy().into_owned()],
    )
    .unwrap();
    let before = list_pages(&db, &book).unwrap();
    assert_eq!((&*before[0].id, &*before[1].id), ("page-1", "page-0"));
    let cache = paths.clean_cache_dir.join(&book).join("page-1.png");
    fs::create_dir(cache.parent().unwrap()).unwrap();
    fs::write(&cache, &e).unwrap();
    db.write(|conn| {
        conn.execute_batch(
            "UPDATE reading_state SET layout_mode='strip', current_page_index=0, scroll_offset_y=850,
              bookmarks_json='[0,2]' WHERE book_id='original-book';
             UPDATE pages SET clean_image_path='cache/clean/original-book/page-1.png', page_locked=1,
              translate_status='done', inpaint_status='done' WHERE id='page-1';
             INSERT INTO regions (id,page_id,bbox_x,bbox_y,bbox_w,bbox_h,translated_text,font_size,
              translation_locked,inpaint_locked,manual_edited,updated_at)
              VALUES ('region','page-1',0.1,0.2,0.3,0.4,'已有译文',28,1,1,1,'old');
             INSERT INTO issue_markers (id,book_id,page_id,region_id,pos_x,pos_y,note,created_at)
              VALUES ('mark','original-book','page-1','region',0.4,0.6,'已有打点','old');"
        )?;
        Ok(())
    }).unwrap();

    let section = first_section(&db, &book);
    let (token, chapter_id) = current_rule(&section);
    assert_eq!(
        apply(&db, book.clone(), chapter_id.clone(), token).unwrap(),
        2
    );
    let after = list_pages(&db, &book).unwrap();
    assert_eq!(
        (&*after[0].id, &*after[1].id, &after[2].id),
        ("page-0", "page-1", &before[2].id)
    );
    assert_eq!(after[1].rel_path, before[0].rel_path);
    assert_eq!(after[1].updated_at, before[0].updated_at);
    assert!(after[1].page_locked);
    assert_eq!(after[1].inpaint_status, "done");
    assert_eq!(read_page_raw(&db, &after[0].id).unwrap().bytes, a);
    assert_eq!(read_page_raw(&db, &after[1].id).unwrap().bytes, e);
    assert_eq!(fs::read(cache).unwrap(), e);
    assert_eq!(fs::read(archive).unwrap(), bytes);
    assert_eq!(
        get_book_summary(&db, &book)
            .unwrap()
            .unwrap()
            .cover_page_id
            .as_deref(),
        Some("page-1")
    );
    let reading = get_reading_state(&db, &book).unwrap();
    assert_eq!(
        (
            reading.current_page_index,
            reading.scroll_offset_y,
            reading.bookmarks_json.as_str()
        ),
        (1, 0.0, "[1,2]")
    );
    db.read(|conn| {
        let region: (String, f64, i64, i64, i64) = conn.query_row(
            "SELECT translated_text,font_size,translation_locked,inpaint_locked,manual_edited
             FROM regions WHERE id='region' AND page_id='page-1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let mark: (String, f64, f64) = conn.query_row(
            "SELECT note,pos_x,pos_y FROM issue_markers WHERE id='mark' AND page_id='page-1' AND region_id='region'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(region, ("已有译文".into(), 28.0, 1, 1, 1));
        assert_eq!(mark, ("已有打点".into(), 0.4, 0.6));
        Ok(())
    }).unwrap();
    assert!(apply(&db, book, chapter_id, token).is_err());
}

#[test]
fn archive_order_checks_source_changes_and_hidden_duplicate_entries() {
    let (root, _, db) = tmp_fa("g18-order-stale");
    let (a, e, bytes) = sources();
    let path = root.join("legacy.zip");
    fs::write(&path, bytes).unwrap();
    let book = insert_legacy_book(&db, &path);
    let section = first_section(&db, &book);
    let (token, chapter_id) = current_rule(&section);
    fs::write(&path, build_legacy_zip(&[(A, &e), (E, &a)])).unwrap();
    let err = apply(&db, book.clone(), chapter_id, token).unwrap_err();
    assert!(err.to_string().contains("预览已失效"), "{err}");
    fs::write(&path, build_legacy_zip(&[(A, &a), (E, &e), (A, &e)])).unwrap();
    let duplicate = first_section(&db, &book);
    assert_eq!(duplicate["status"], "blocked");
    assert!(duplicate["message"].as_str().unwrap().contains("重名"));
    assert_eq!(list_pages(&db, &book).unwrap()[0].id, "page-1");
}

#[test]
fn archive_order_leaves_books_already_sorted_by_current_import() {
    let (root, _, db) = tmp_fa("g18-order-current");
    let (_, _, bytes) = sources();
    let path = root.join("current.zip");
    fs::write(&path, bytes).unwrap();
    let book = import_archive(&db, &path, "ja".into(), "skip".into()).unwrap();
    let section = first_section(&db, &book.id);
    assert_eq!(section["status"], "unchanged");
    assert!(section["choices"].as_array().unwrap().is_empty());
}
