//! 批量扫描多层级章节、双层去重、自动插队排序与旧书章节整理集成回归测试。

use std::fs;
use std::path::Path;

use crate::db::repo_books_meta::create_book;
use crate::db::repo_chapters::list_book_chapters;
use crate::media::chapter_batch_apply::{
    apply_organize_book_chapters, batch_import_chapters_to_book, BatchChapterImportItem,
    OrganizeChapterApplyItem,
};
use crate::media::chapter_batch_scan::{preview_organize_book_chapters, scan_chapters_for_book};
use crate::media::chapter_parse::ChapterKind;
use crate::media::importer_scan::import_chapter_to_book;

fn write_tiny_png(dir: &Path, name: &str) {
    fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    fs::write(&p, crate::tests_final_audit::png_bytes(4, 4, [10, 20, 30])).unwrap();
}

#[test]
fn scan_batch_import_dedup_auto_sort_and_organize_preserve_disk_files() {
    let (root, _, db) = crate::tests_final_audit::tmp_fa("batch-chapters");
    let series = root.join("MyManga");
    let ep1 = series.join("ep01");
    let ep3 = series.join("Chapter 03");
    write_tiny_png(&ep1, "01.png");
    write_tiny_png(&ep3, "01.png");

    let book = create_book(&db, "测试漫".into(), "ja".into(), "skip".into(), None, None).unwrap();
    import_chapter_to_book(&db, book.id.clone(), "ep01".into(), "folder".into(), vec![ep1.to_string_lossy().into()]).unwrap();
    import_chapter_to_book(&db, book.id.clone(), "Chapter 03".into(), "folder".into(), vec![ep3.to_string_lossy().into()]).unwrap();

    // 新增嵌套多层级、不同命名规则、疑似同话（换源第3话）、小数番外、卷尾番外与 >=80页纯数字卷
    let ep2_nested = series.join("nested").join("02 - Awakening").join("raw");
    let ep3_mirror = series.join("mirror").join("第3话");
    let ep2_5 = series.join("2.5 番外 温泉");
    let ex1 = series.join("Extra 1 后记");
    let big_vol = series.join("01");
    write_tiny_png(&ep2_nested, "01.png");
    write_tiny_png(&ep3_mirror, "01.png");
    write_tiny_png(&ep2_5, "01.png");
    write_tiny_png(&ex1, "01.png");
    for i in 0..80 {
        write_tiny_png(&big_vol, &format!("{i:03}.png"));
    }

    let cands = scan_chapters_for_book(&db, book.id.clone(), vec![series.to_string_lossy().into()]).unwrap();
    assert_eq!(cands.len(), 7);

    let find = |needle: &str| cands.iter().find(|c| c.display_rel.contains(needle)).unwrap();
    assert_eq!(find("ep01").status, "exists_path");
    assert!(!find("ep01").selected);
    assert_eq!(find("Chapter 03").status, "exists_path");
    assert_eq!(find("第3话").status, "duplicate_logical");
    assert!(!find("第3话").selected);

    let c2 = find("02 - Awakening");
    assert_eq!(c2.status, "new");
    assert!(c2.selected);
    assert_eq!(c2.suggested_title, "第 2 话");
    assert_eq!(c2.subtitle.as_deref(), Some("Awakening"));

    let c_vol = find("01");
    assert_eq!(c_vol.kind, ChapterKind::Volume);
    assert_eq!(c_vol.suggested_title, "第 1 卷");

    let c_ex_mid = find("2.5");
    assert_eq!(c_ex_mid.suggested_title, "番外 2.5");
    assert_eq!(c_ex_mid.subtitle.as_deref(), Some("温泉"));

    let c_ex_tail = find("Extra 1");
    assert_eq!(c_ex_tail.suggested_title, "番外 1");

    // 批量导入默认勾选的新增项并自动插队排序
    let items: Vec<_> = cands
        .iter()
        .filter(|c| c.selected)
        .map(|c| BatchChapterImportItem {
            source_type: c.source_type.clone(),
            source_path: c.source_path.clone(),
            title: c.suggested_title.clone(),
        })
        .collect();
    let res = batch_import_chapters_to_book(&db, book.id.clone(), items, true).unwrap();
    assert_eq!(res.imported_count, 4);
    assert_eq!(res.imported_pages, 83);
    assert!(res.failures.is_empty());

    let ordered = list_book_chapters(&db, &book.id).unwrap();
    let titles: Vec<&str> = ordered.iter().map(|c| c.title.as_str()).collect();
    // 卷在前，随后 第1话(ep01) < 第2话 < 番外2.5 < 第3话(Chapter 03) < 番外1
    assert_eq!(titles, ["第 1 卷", "ep01", "第 2 话", "番外 2.5", "Chapter 03", "番外 1"]);

    // 对整书执行一键整理章节名（旧的 ep01 与 Chapter 03 自动规范为 第 1 话 / 第 3 话）
    let preview = preview_organize_book_chapters(&db, book.id.clone()).unwrap();
    let apply_items: Vec<_> = preview
        .iter()
        .map(|p| OrganizeChapterApplyItem {
            chapter_id: p.chapter_id.clone(),
            title: p.suggested_title.clone(),
        })
        .collect();
    apply_organize_book_chapters(&db, book.id.clone(), apply_items, true).unwrap();
    let final_titles: Vec<String> = list_book_chapters(&db, &book.id).unwrap().into_iter().map(|c| c.title).collect();
    assert_eq!(final_titles, ["第 1 卷", "第 1 话", "第 2 话", "番外 2.5", "第 3 话", "番外 1"]);

    // 确认硬盘原目录丝毫未改名
    assert!(ep1.is_dir() && ep2_nested.is_dir() && ep3.is_dir() && big_vol.is_dir());
}

#[test]
fn parses_mixed_naming_hierarchy_volumes_extras_and_derives_clean_subtitle() {
    use crate::media::chapter_parse::{
        compare_parsed_chapters, derive_chapter_subtitle, parse_chapter_segments,
    };
    use std::cmp::Ordering;

    let ch = parse_chapter_segments(&["Vol.02", "Ch.12.5 - Rainy Day", "raw"], 24);
    assert_eq!((ch.kind, ch.volume, ch.main_num, ch.sub_num), (ChapterKind::Chapter, Some(2), Some(12), Some(5)));
    assert_eq!(ch.suggested_title, "第 2 卷 第 12.5 话");
    assert_eq!(ch.subtitle.as_deref(), Some("Rainy Day"));

    let vol_by_pages = parse_chapter_segments(&["01"], 120);
    assert_eq!((vol_by_pages.kind, vol_by_pages.volume), (ChapterKind::Volume, Some(1)));
    let ch_by_pages = parse_chapter_segments(&["01"], 22);
    assert_eq!(ch_by_pages.suggested_title, "第 1 话");
    assert_eq!(parse_chapter_segments(&["제3화"], 20).suggested_title, "第 3 话");
    assert_eq!(parse_chapter_segments(&["第十二卷"], 90).suggested_title, "第 12 卷");
    assert_eq!(parse_chapter_segments(&["MyManga#12"], 20).suggested_title, "第 12 话");

    let ex_mid = parse_chapter_segments(&["番外 12.5 温泉回"], 15);
    assert_eq!(ex_mid.suggested_title, "番外 12.5");
    assert_eq!(ex_mid.subtitle.as_deref(), Some("温泉回"));
    let ex_tail = parse_chapter_segments(&["Extra 1 后记"], 10);
    assert_eq!(ex_tail.suggested_title, "番外 1");
    assert_eq!(compare_parsed_chapters(&ch_by_pages, "1", &ex_mid, "12.5"), Ordering::Less);
    assert_eq!(compare_parsed_chapters(&ex_mid, "12.5", &ex_tail, "ex1"), Ordering::Less);

    assert_eq!(
        derive_chapter_subtitle(
            "第 72 卷",
            "folder",
            r"H:\漫画\LQ\LQ_Little_Queen_v72\[Anthology]_LQ_-Liiiiittle_Quuuueen-_Vol._72_[scan]",
            210
        )
        .as_deref(),
        Some("LQ -Liiiiittle Quuuueen")
    );
}
