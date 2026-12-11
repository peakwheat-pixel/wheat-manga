//! 第 6 节直接修条目的回归测试：N2（删章节与擦除落盘的孤儿底图）、N10（PDF 内容流上限）。
//! N7 的写库失败日志在进程级全局日志目录里，需要的隔离与 `LogDirGuard` 一致，没有放进本文件

use std::fs;

use lopdf::{dictionary, Document, Stream};

use crate::db::repo_chapters::delete_chapter;
use crate::error::AppError;
use crate::media::importer::{import_archive, import_pdf};
use crate::media::pdf_budget::read_page_content_bounded;
use crate::tests_final_audit::{png_bytes, tmp_fa};

/// N10：单幅位图页的正常内容流照常放行（闸门不能误伤）
#[test]
fn pdf_content_stream_gate_accepts_normal_single_image_page() {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(dictionary! {}, b"q 8 0 0 8 0 0 cm /Im0 Do Q".to_vec()));
    let page_id = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id });
    let out = read_page_content_bounded(&doc, page_id, 1).unwrap();
    assert!(out.windows(2).any(|w| w == b"Do"));
}

/// N10：内容流压缩长度超过单页上限时，在解压之前就拒绝
#[test]
fn pdf_content_stream_gate_rejects_oversized_stream_before_decompress() {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    // 64KB 以上的原始内容（未压缩）：压缩长度已超限，不必构造真正的炸弹
    let big = vec![b' '; 65 * 1024];
    let content_id = doc.add_object(Stream::new(dictionary! {}, big));
    let page_id = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id });
    let err = read_page_content_bounded(&doc, page_id, 7).unwrap_err();
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("第 7 页"), "{err}");
    assert!(err.to_string().contains("解压炸弹"), "{err}");
}

/// N10：解压后累计超过 1MB 的内容流同样拒绝（用可压缩的重复数据，压缩后很小）
#[test]
fn pdf_content_stream_gate_rejects_decompressed_output_above_cap() {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    // 全空格的 2MB 内容流，Flate 压缩后只有几 KB，能通过压缩长度检查，但解压后超过 1MB
    let mut stream = Stream::new(dictionary! {}, vec![b' '; 2 * 1024 * 1024]);
    stream.compress().unwrap();
    assert!(stream.content.len() < 64 * 1024, "夹具的压缩长度必须在压缩长度上限之内");
    let content_id = doc.add_object(stream);
    let page_id = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id });
    let err = read_page_content_bounded(&doc, page_id, 3).unwrap_err();
    assert!(err.to_string().contains("解压炸弹"), "{err}");
}

/// N2：底部缓存文件已落盘但 pages.clean_image_path 还没写库时删章节，孤儿底图也必须被删掉
#[test]
fn delete_chapter_removes_orphan_clean_file_not_referenced_by_pages() {
    let (root, paths, db) = tmp_fa("n2-orphan");
    let zip_path = root.join("book.zip");
    write_single_page_zip(&zip_path);
    let book = import_archive(&db, &zip_path, "ja".into(), "skip".into()).unwrap();
    let page_id: String = db.read(|c| Ok(c.query_row("SELECT id FROM pages LIMIT 1", [], |r| r.get(0))?)).unwrap();

    // 模拟擦除的中间态：文件已经写到确定路径，pages 行还没更新
    let clean_target = paths.checked_clean_target(&book.id, &page_id).unwrap();
    fs::write(&clean_target, png_bytes(8, 8, [1, 2, 3])).unwrap();
    assert!(clean_target.is_file());
    let recorded: Option<String> = db
        .read(|c| Ok(c.query_row("SELECT clean_image_path FROM pages WHERE id = ?1", [&page_id], |r| r.get(0))?))
        .unwrap();
    assert!(recorded.is_none(), "夹具要覆盖「文件已落盘、路径没入库」的中间态");

    let chapter_id: String = db
        .read(|c| Ok(c.query_row("SELECT id FROM chapters WHERE book_id = ?1 LIMIT 1", [&book.id], |r| r.get(0))?))
        .unwrap();
    delete_chapter(&db, chapter_id).unwrap();
    assert!(!clean_target.exists(), "删章节后确定性路径上的孤儿底图必须被清除");
}

/// N2：擦除写底图时页面已被删除，写库前先确认页还在，不再落盘
#[test]
fn clean_write_refuses_after_page_deleted() {
    let (root, paths, db) = tmp_fa("n2-refuse");
    let zip_path = root.join("book2.zip");
    write_single_page_zip(&zip_path);
    let book = import_archive(&db, &zip_path, "ja".into(), "skip".into()).unwrap();
    let page_id: String = db.read(|c| Ok(c.query_row("SELECT id FROM pages LIMIT 1", [], |r| r.get(0))?)).unwrap();
    let chapter_id: String = db
        .read(|c| Ok(c.query_row("SELECT id FROM chapters WHERE book_id = ?1 LIMIT 1", [&book.id], |r| r.get(0))?))
        .unwrap();
    delete_chapter(&db, chapter_id).unwrap();

    let buf = crate::ai::traits::ImageBuffer { width: 4, height: 4, rgb: vec![9; 4 * 4 * 3] };
    let err = crate::pipeline::inpaint_crop::save_clean_png_atomic(&db, &book.id, &page_id, &buf).unwrap_err();
    assert!(err.to_string().contains("页面已被删除"), "{err}");
    let target = paths.checked_clean_target(&book.id, &page_id).unwrap();
    assert!(!target.exists(), "页已删除时不得再写底图文件");
}

fn write_single_page_zip(path: &std::path::Path) {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let file = fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file("01.png", SimpleFileOptions::default()).unwrap();
    zip.write_all(&png_bytes(8, 8, [1, 2, 3])).unwrap();
    zip.finish().unwrap();
}

/// N10 的夹具自检：用一次真实的 PDF 导入确认单图页仍能通过校验（上面的构造均为纯 Document 级）
#[test]
fn pdf_single_image_import_still_succeeds() {
    let (root, _paths, db) = tmp_fa("n10-normal");
    let path = root.join("normal.pdf");
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 8, "Height" => 8,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
        },
        vec![180_u8; 8 * 8 * 3],
    );
    image.compress().unwrap();
    let image_id = doc.add_object(image);
    let resources = doc.add_object(dictionary! { "XObject" => dictionary! { "Im0" => image_id } });
    let contents = doc.add_object(Stream::new(dictionary! {}, b"q 8 0 0 8 0 0 cm /Im0 Do Q".to_vec()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 8.into(), 8.into()],
        "Resources" => resources, "Contents" => contents
    });
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.objects.insert(pages_id, dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into());
    doc.trailer.set("Root", catalog);
    doc.save(&path).unwrap();
    import_pdf(&db, &path, "ja".into(), "skip".into()).unwrap();
}
