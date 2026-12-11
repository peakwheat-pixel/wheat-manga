use std::{fs, path::Path};

use crate::db::{
    models::ReadingStateItem,
    repo_books::{list_books, list_pages},
    repo_books_meta::batch_delete_books,
    repo_chapters::{delete_chapter, list_book_chapters, reorder_chapters},
    repo_reading::{get_reading_state, save_reading_state},
    DbManager,
};
use crate::media::{importer::import_folder, importer_scan::import_chapter_to_book};
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn book_with_three_chapters(db: &DbManager, root: &Path) -> (String, Vec<String>) {
    let mut paths = Vec::new();
    for chapter in 1..=3 {
        let folder = root.join(format!("chapter-{chapter}"));
        fs::create_dir(&folder).unwrap();
        for page in 1..=2 {
            fs::write(
                folder.join(format!("{page}.png")),
                png_bytes(8, 8, [1, 2, 3]),
            )
            .unwrap();
        }
        paths.push(folder);
    }
    let book = import_folder(db, &paths[0], "ja".into(), "skip".into()).unwrap();
    for folder in &paths[1..] {
        import_chapter_to_book(
            db,
            book.id.clone(),
            String::new(),
            "folder".into(),
            vec![folder.to_string_lossy().into_owned()],
        )
        .unwrap();
    }
    let chs = list_book_chapters(db, &book.id).unwrap();
    (book.id, chs.into_iter().map(|chapter| chapter.id).collect())
}

fn save_anchor(db: &DbManager, book_id: &str, layout: &str, current: i64, bookmarks: &str) {
    save_reading_state(
        db,
        ReadingStateItem {
            book_id: book_id.into(),
            current_page_index: current,
            scroll_offset_y: 77.0,
            read_direction: "ltr".into(),
            layout_mode: layout.into(),
            bookmarks_json: bookmarks.into(),
            updated_at: String::new(),
        },
    )
    .unwrap();
}

#[test]
fn chapter_reorder_keeps_page_identity_and_resets_strip_offset() {
    let (root, _, db) = tmp_fa("f02-reorder");
    let (book, chapters) = book_with_three_chapters(&db, &root);
    let before = list_pages(&db, &book).unwrap();
    save_anchor(&db, &book, "strip", 4, "[1,4]");
    let order = vec![
        chapters[2].clone(),
        chapters[0].clone(),
        chapters[1].clone(),
    ];
    reorder_chapters(&db, book.clone(), order.clone()).unwrap();

    let state = get_reading_state(&db, &book).unwrap();
    let after = list_pages(&db, &book).unwrap();
    assert_eq!(state.current_page_index, 0);
    assert_eq!(after[0].id, before[4].id);
    assert_eq!(state.bookmarks_json, "[0,3]");
    assert_eq!(after[3].id, before[1].id);
    assert_eq!(state.scroll_offset_y, 0.0);
    assert_eq!(state.read_direction, "ltr");

    save_anchor(&db, &book, "strip", 0, "[0,3]");
    reorder_chapters(&db, book.clone(), order).unwrap();
    assert_eq!(get_reading_state(&db, &book).unwrap().scroll_offset_y, 77.0);
}

#[test]
fn deleting_earlier_chapter_preserves_the_surviving_page_and_bookmark() {
    let (root, _, db) = tmp_fa("f02-delete-earlier");
    let (book, chapters) = book_with_three_chapters(&db, &root);
    let before = list_pages(&db, &book).unwrap();
    save_anchor(&db, &book, "strip", 4, "[1,4]");
    delete_chapter(&db, chapters[0].clone()).unwrap();
    let state = get_reading_state(&db, &book).unwrap();
    assert_eq!(state.current_page_index, 2);
    assert_eq!(list_pages(&db, &book).unwrap()[2].id, before[4].id);
    assert_eq!(state.bookmarks_json, "[2]");
    assert_eq!(state.scroll_offset_y, 0.0);
}

#[test]
fn deleting_current_chapter_uses_next_then_previous_surviving_page() {
    let (root, _, db) = tmp_fa("f02-delete-current");
    let (book, chapters) = book_with_three_chapters(&db, &root);
    let before = list_pages(&db, &book).unwrap();
    save_anchor(&db, &book, "double", 2, "[0,2,4]");
    delete_chapter(&db, chapters[1].clone()).unwrap();
    let state = get_reading_state(&db, &book).unwrap();
    assert_eq!(state.current_page_index, 2);
    assert_eq!(list_pages(&db, &book).unwrap()[2].id, before[4].id);
    assert_eq!(state.bookmarks_json, "[0,2]");

    delete_chapter(&db, chapters[2].clone()).unwrap();
    let state = get_reading_state(&db, &book).unwrap();
    assert_eq!(state.current_page_index, 1);
    assert_eq!(list_pages(&db, &book).unwrap()[1].id, before[1].id);
    assert_eq!(state.bookmarks_json, "[0]");

    delete_chapter(&db, chapters[0].clone()).unwrap();
    let state = get_reading_state(&db, &book).unwrap();
    assert!(list_pages(&db, &book).unwrap().is_empty());
    assert_eq!(state.current_page_index, 0);
    assert_eq!(state.bookmarks_json, "[]");
}

#[test]
fn chapter_change_does_not_guess_an_ambiguous_strip_anchor() {
    let (root, _, db) = tmp_fa("f02-strip-gap");
    let (book, chapters) = book_with_three_chapters(&db, &root);
    let hidden_id = list_pages(&db, &book).unwrap()[1].id.clone();
    db.write(move |conn| {
        conn.execute("UPDATE pages SET is_trashed = 1 WHERE id = ?1", [hidden_id])?;
        Ok(())
    })
    .unwrap();
    save_anchor(&db, &book, "strip", 3, "[0,3]");

    let order = vec![
        chapters[2].clone(),
        chapters[0].clone(),
        chapters[1].clone(),
    ];
    let err = reorder_chapters(&db, book.clone(), order).unwrap_err();
    assert!(err.to_string().contains("无法安全映射"));
    let actual: Vec<_> = list_book_chapters(&db, &book)
        .unwrap()
        .into_iter()
        .map(|chapter| chapter.id)
        .collect();
    assert_eq!(actual, chapters);
    assert_eq!(get_reading_state(&db, &book).unwrap().scroll_offset_y, 77.0);

    save_anchor(&db, &book, "single", 1, "[1]");
    let before = list_pages(&db, &book).unwrap();
    delete_chapter(&db, chapters[0].clone()).unwrap();
    let state = get_reading_state(&db, &book).unwrap();
    assert_eq!(state.current_page_index, 0);
    assert_eq!(list_pages(&db, &book).unwrap()[0].id, before[1].id);
    assert_eq!(state.bookmarks_json, "[0]");
}

#[test]
fn batch_delete_reports_each_result_and_continues_after_a_missing_book() {
    let (root, _, db) = tmp_fa("f03-mixed");
    let image = png_bytes(8, 8, [3, 4, 5]);
    let mut sources = Vec::new();
    let mut books = Vec::new();
    for name in ["first", "untouched", "last"] {
        let folder = root.join(name);
        fs::create_dir(&folder).unwrap();
        let original = folder.join("01.png");
        fs::write(&original, &image).unwrap();
        sources.push(original);
        books.push(
            import_folder(&db, &folder, "ja".into(), "skip".into())
                .unwrap()
                .id,
        );
    }
    let result = batch_delete_books(
        &db,
        vec![
            books[0].clone(),
            "missing-book".into(),
            books[2].clone(),
            books[0].clone(),
        ],
    );
    assert_eq!(
        result.removed_book_ids,
        [books[0].clone(), books[2].clone()]
    );
    assert_eq!(result.failures.len(), 1);
    assert_eq!(result.failures[0].book_id, "missing-book");
    assert!(result.failures[0].error.contains("书籍不存在"));
    let remaining = list_books(&db).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, books[1]);
    assert!(sources.iter().all(|path| fs::read(path).unwrap() == image));
}
