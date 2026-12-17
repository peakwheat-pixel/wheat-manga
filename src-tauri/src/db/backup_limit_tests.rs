//! 备份包限额与白名单（P2-O）的反例固化：恢复与备份自检共用 `check_or_extract`

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::backup_restore::check_or_extract;
use crate::error::AppResult;

type Entry = (String, Vec<u8>);

fn entry(name: &str, data: &[u8]) -> Entry {
    (name.to_string(), data.to_vec())
}

fn build(entries: &[Entry]) -> (crate::tests::TempDirGuard, PathBuf) {
    let dir = crate::tests::TempDirGuard::new("nmv2-zip-limit");
    let path = dir.join("backup.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        w.start_file(name.as_str(), opts).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap();
    (dir, path)
}

fn check(path: &Path) -> AppResult<String> {
    check_or_extract(fs::File::open(path).unwrap(), None).map(|cache| if cache { "带缓存" } else { "不带缓存" }.to_string())
}

/// 只接受 `library.sqlite`、`manifest.json` 与 `cache/clean/<书>/<页>.png`；其余条目让整个包被拒绝
#[test]
fn backup_zip_whitelist_is_enforced() {
    let base = [entry("library.sqlite", b"sqlite-bytes"), entry("manifest.json", br#"{"schema_version":1,"includes_clean_cache":true}"#)];
    let (_dir, path) = build(&[base[0].clone(), base[1].clone(), entry("cache/clean/b/p.png", b"png")]);
    assert_eq!(check(&path).unwrap(), "带缓存");

    for (name, what) in [
        ("cache/clean/b/Thumbs.db", "非图片文件"),
        ("cache/clean/b/../../escape.png", "路径穿越"),
        ("cache/clean/b/NUL.png", "保留设备名"),
        ("cache/clean/b/side.png:stream", "备用数据流"),
        ("cache/clean/b/trailing..png ", "以空格结尾"),
    ] {
        let (_dir, path) = build(&[base[0].clone(), base[1].clone(), entry(name, b"x")]);
        let err = check(&path).unwrap_err().to_string();
        assert!(err.contains("非法路径"), "{what} {name}: {err}");
    }
    // 仅大小写不同的重复条目：在 Windows 上解压会相互覆盖
    let (_dir, path) = build(&[
        base[0].clone(), base[1].clone(), entry("cache/clean/b/a.png", b"x"), entry("cache/clean/B/a.png", b"x"),
    ]);
    assert!(check(&path).unwrap_err().to_string().contains("非法路径"), "仅大小写不同的重复条目");

    let (_dir, path) = build(&[base[1].clone()]);
    assert!(check(&path).unwrap_err().to_string().contains("缺少 library.sqlite"));
    // 清单与包内容是否一致由随后的库校验负责，这一层只报告包内是否含缓存
    let (_dir, path) = build(&[base[0].clone(), entry("manifest.json", br#"{"schema_version":1,"includes_clean_cache":false}"#), entry("cache/clean/b/p.png", b"png")]);
    assert_eq!(check(&path).unwrap(), "带缓存");
}

/// 条目数超过上限的包整体拒绝，不逐个解压
#[test]
fn backup_zip_with_too_many_entries_is_rejected() {
    let mut many: Vec<Entry> = (0..100_001).map(|i| entry(&format!("cache/clean/b/{i}.png"), b"")).collect();
    many.insert(0, entry("library.sqlite", b"sqlite-bytes"));
    let (_dir, path) = build(&many);
    assert!(check(&path).unwrap_err().to_string().contains("超过安全上限"));
}

#[test]
fn restore_validation_rejects_bad_region_geometry_and_builtin_tamper() {
    let dir = crate::tests::TempDirGuard::new("nmv2-restore-geom");
    let db_path = dir.join("staged.sqlite");
    let manifest_path = dir.join("manifest.json");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    super::schema::init_schema_and_seeds(&conn).unwrap();
    conn.execute("INSERT INTO books (id, title, source_type, source_path, created_at, updated_at) VALUES ('b1','t','folder','c:/x','t','t')", []).unwrap();
    conn.execute("INSERT INTO pages (id, book_id, page_index, rel_path, width, height, updated_at) VALUES ('p1','b1',0,'01.png',100,100,'t')", []).unwrap();
    conn.execute("INSERT INTO regions (id, page_id, sort_order, bbox_x, bbox_y, bbox_w, bbox_h, updated_at) VALUES ('r1','p1',0,1.5,0.1,0.2,0.2,'t')", []).unwrap();
    drop(conn);
    let err = super::restore_validation::verify_staged_backup_db(&db_path, &manifest_path, false).unwrap_err().to_string();
    assert!(err.contains("越界"), "{err}");

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute("UPDATE regions SET bbox_x = 0.1 WHERE id = 'r1'", []).unwrap();
    conn.execute("UPDATE prompt_templates SET system_prompt = 'tampered' WHERE id = 'builtin-ja-casual'", []).unwrap();
    drop(conn);
    let err = super::restore_validation::verify_staged_backup_db(&db_path, &manifest_path, false).unwrap_err().to_string();
    assert!(err.contains("内置 Prompt"), "{err}");
}

#[test]
fn restore_accepts_backup_predating_mature_preset_but_rejects_preset_tamper() {
    let dir = crate::tests::TempDirGuard::new("nmv2-restore-preset");
    let db_path = dir.join("staged.sqlite");
    let manifest = dir.join("manifest.json");
    let verify = || super::restore_validation::verify_staged_backup_db(&db_path, &manifest, false);
    for preset_id in [
        super::builtin_templates::MATURE_TEMPLATE_ID,
        super::builtin_templates::EN_WEBTOON_TEMPLATE_ID,
    ] {
        let id = [preset_id];
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        super::schema::init_schema_and_seeds(&conn).unwrap();
        verify().unwrap();
        conn.execute("DELETE FROM prompt_templates WHERE id = ?1", id).unwrap();
        verify().unwrap();
        super::schema::init_schema_and_seeds(&conn).unwrap();
        conn.execute("UPDATE prompt_templates SET is_builtin = 0 WHERE id = ?1", id).unwrap();
        assert!(verify().unwrap_err().to_string().contains("内置 Prompt"));
        conn.execute("UPDATE prompt_templates SET is_builtin = 1 WHERE id = ?1", id).unwrap();
    }
}

#[test]
fn migrate_adds_english_language_hint_and_seeds_en_template() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE books (
           id TEXT PRIMARY KEY, title TEXT NOT NULL,
           source_type TEXT NOT NULL CHECK (source_type IN ('folder','zip','cbz','pdf','images','collection','quick')),
           source_path TEXT NOT NULL UNIQUE,
           language_hint TEXT NOT NULL DEFAULT 'auto' CHECK (language_hint IN ('auto','ja','ko')),
           page_count INTEGER NOT NULL DEFAULT 0, cover_page_id TEXT,
           sfx_policy TEXT NOT NULL DEFAULT 'skip' CHECK (sfx_policy IN ('skip','translate')),
           description TEXT NOT NULL DEFAULT '', is_quick_workspace INTEGER NOT NULL DEFAULT 0,
           created_at TEXT NOT NULL, updated_at TEXT NOT NULL
         );
         CREATE TABLE pages (
           id TEXT PRIMARY KEY, book_id TEXT NOT NULL, chapter_id TEXT, page_index INTEGER NOT NULL,
           rel_path TEXT NOT NULL, width INTEGER NOT NULL DEFAULT 0, height INTEGER NOT NULL DEFAULT 0,
           is_webtoon_strip INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'pending',
           translate_status TEXT NOT NULL DEFAULT 'pending', inpaint_status TEXT NOT NULL DEFAULT 'pending',
           error_stage TEXT, error_message TEXT, page_locked INTEGER NOT NULL DEFAULT 0,
           is_trashed INTEGER NOT NULL DEFAULT 0, clean_image_path TEXT, updated_at TEXT NOT NULL
         );
         INSERT INTO books (id, title, source_type, source_path, language_hint, created_at, updated_at)
         VALUES ('b1', 'Old Book', 'folder', 'c:/old', 'ko', 't', 't');",
    ).unwrap();
    super::schema::init_schema_and_seeds(&conn).unwrap();
    conn.execute("UPDATE books SET language_hint = 'en' WHERE id = 'b1'", []).unwrap();
    let en_tpl: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM prompt_templates WHERE id = ?1 AND is_builtin = 1",
            [super::builtin_templates::EN_WEBTOON_TEMPLATE_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(en_tpl, 1);
}

#[test]
fn english_glossary_matching_is_case_insensitive() {
    use crate::ai::translate::{term_contains_ci, term_eq_ci};
    assert!(term_eq_ci("Han Taepyung", "han taepyung"));
    assert!(term_eq_ci("Ms. Yoo", "MS. YOO"));
    assert!(term_contains_ci("Hidden Cam?? Ms. YOO! WHAT'S GOING ON??", "Ms. Yoo"));
    assert!(term_contains_ci("But good job, han taepyung.", "Han Taepyung"));
    assert!(!term_contains_ci("Hello world", "Taepyung"));
}
