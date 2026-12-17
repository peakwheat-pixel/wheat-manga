use super::{
    backup::{create_backup, restore_backup_with_trust},
    paths::AppPaths,
    repo_books::{get_book_summary, list_pages},
    repo_regions::list_page_regions,
    DbManager,
};
use crate::{error::AppError, tests::TempDirGuard, tests_final_audit::png_bytes};
use rusqlite::Connection;
use std::{fs, path::Path};

fn open_migrated_db(root: &Path) -> DbManager {
    let source = root.join("manga");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("01.png"), png_bytes(8, 8, [16, 32, 48])).unwrap();
    let paths = AppPaths::from_root(root.join("data"), true).unwrap();
    {
        let conn = Connection::open(&paths.db_file).unwrap();
        // SCHEMA_SQL from the v0.1.0 tag (3a8377d5251dc6712f254eec5d00987083de647f).
        conn.execute_batch(include_str!("test_fixtures/v0.1.0-schema.sql"))
            .unwrap();
        conn.execute(
            "INSERT INTO books (id, title, source_type, source_path, page_count, cover_page_id, created_at, updated_at)
             VALUES ('b1', 'Saved title', 'folder', ?1, 1, 'p1', 't', 't')",
            [source.to_str().unwrap()],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO pages (id, book_id, page_index, rel_path, width, height, updated_at)
             VALUES ('p1', 'b1', 0, '01.png', 8, 8, 't');
             INSERT INTO regions (id, page_id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h, translated_text, updated_at)
             VALUES ('r1', 'p1', 0, 0.1, 0.1, 0.4, 0.4, 'Saved translation', 't');",
        )
        .unwrap();
    }
    DbManager::open(paths).unwrap()
}

fn change_live_book(db: &DbManager) {
    db.write(|conn| {
        conn.execute_batch(
            "UPDATE books SET title = 'Live title' WHERE id = 'b1';
             UPDATE regions SET translated_text = 'Live translation' WHERE id = 'r1';",
        )?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn migrated_v0_1_0_backup_restores_book_page_and_translation() {
    let root = TempDirGuard::new("nmv2-restore-v010");
    let db = open_migrated_db(&root);
    db.read(|conn| {
        for table in ["books", "pages"] {
            let ddl: String = conn.query_row(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )?;
            assert!(
                ddl.starts_with(&format!("CREATE TABLE \"{table}\" (")),
                "{ddl}"
            );
        }
        Ok(())
    })
    .unwrap();
    let snap = create_backup(&db, false, "backup").unwrap();
    change_live_book(&db);
    let result = restore_backup_with_trust(&db, &snap.filename, None).unwrap();
    assert!(result.db_restored);
    assert_eq!(
        get_book_summary(&db, "b1").unwrap().unwrap().title,
        "Saved title"
    );
    let pages = list_pages(&db, "b1").unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].id, "p1");
    let regions = list_page_regions(&db, "p1").unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].id, "r1");
    assert_eq!(regions[0].translated_text, "Saved translation");
}

fn assert_migrated_backup_schema_rejected(ddl: &'static str) {
    let root = TempDirGuard::new("nmv2-restore-v010-reject");
    let db = open_migrated_db(&root);
    db.write(move |conn| {
        conn.execute_batch(ddl)?;
        Ok(())
    })
    .unwrap();
    let snap = create_backup(&db, false, "backup").unwrap();
    change_live_book(&db);
    let err = restore_backup_with_trust(&db, &snap.filename, None).unwrap_err();
    assert!(
        matches!(&err, AppError::Validation(message) if message.contains("备份结构与应用不一致")),
        "{err}"
    );
    assert_eq!(
        get_book_summary(&db, "b1").unwrap().unwrap().title,
        "Live title"
    );
    assert_eq!(
        list_page_regions(&db, "p1").unwrap()[0].translated_text,
        "Live translation"
    );
}

#[test]
fn migrated_backup_with_extra_trigger_is_rejected() {
    assert_migrated_backup_schema_rejected(
        "CREATE TRIGGER extra_trigger AFTER UPDATE ON books BEGIN SELECT 1; END;",
    );
}

#[test]
fn migrated_backup_with_extra_view_is_rejected() {
    assert_migrated_backup_schema_rejected("CREATE VIEW extra_view AS SELECT id FROM pages;");
}

#[test]
fn migrated_backup_with_changed_table_is_rejected() {
    assert_migrated_backup_schema_rejected("ALTER TABLE books ADD COLUMN extra_column TEXT;");
}

#[test]
fn legacy_backup_without_en_constraint_and_en_template_is_accepted() {
    let dir = TempDirGuard::new("nmv2-restore-pre-en");
    let db_path = dir.join("staged.sqlite");
    let manifest = dir.join("manifest.json");
    {
        let conn = Connection::open(&db_path).unwrap();
        super::schema::init_schema_and_seeds(&conn).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
CREATE TABLE books_legacy (
  id                 TEXT PRIMARY KEY,
  title              TEXT NOT NULL,
  source_type        TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images', 'collection', 'quick')),
  source_path        TEXT NOT NULL UNIQUE,
  language_hint      TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto', 'ja', 'ko')),
  page_count         INTEGER NOT NULL DEFAULT 0,
  cover_page_id      TEXT,
  sfx_policy         TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip', 'translate')),
  description        TEXT NOT NULL DEFAULT '',
  is_quick_workspace INTEGER NOT NULL DEFAULT 0,
  created_at         TEXT NOT NULL,
  updated_at         TEXT NOT NULL
);
DROP TABLE books;
ALTER TABLE books_legacy RENAME TO books;
DELETE FROM prompt_templates WHERE id = 'builtin-en-webtoon';
PRAGMA foreign_keys = ON;",
        )
        .unwrap();
    }
    super::restore_validation::verify_staged_backup_db(&db_path, &manifest, false).unwrap();
}
