//! G6 审核修复回归（导入部分）：压缩包条目名按本地编码解码（NM-013）、单次导入的图片数量上限（NM-044）。
//! NM-043 把三种来源的收集逻辑合并到 `import_collect.rs`，由既有的导入测试覆盖。

use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use image::{Rgb, RgbImage};
use zip::ZipArchive;

use crate::db::repo_books::list_pages;
use crate::error::AppError;
use crate::media::import_collect::{collect_images_recursive, list_archive_images_limited, MAX_IMPORT_FILES};
use crate::media::import_name::decode_archive_entry_name;
use crate::media::importer::{import_archive, import_folder, import_images};
use crate::media::importer_scan::import_chapter_to_book;
use crate::media::reader::read_page_raw;
use crate::tests_final_audit::{png_bytes, tmp_fa};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 { 0xEDB8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

/// 手写一个只存储不压缩的 ZIP：条目名用给定的原始字节，并且不置 UTF-8 标志（zip 库读出来会是 CP437 乱码）。
/// zip 库的写入接口只接受合法 UTF-8 的名字，所以这种旧式压缩包只能在测试里手写
pub(super) fn build_legacy_zip(entries: &[(&[u8], &[u8])]) -> Vec<u8> {
    let (mut body, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let (offset, crc, len) = (body.len() as u32, crc32(data), data.len() as u32);
        body.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        // 版本、标志（不置 UTF-8 位）、存储方式、修改时间、修改日期
        for word in [20_u16, 0, 0, 0, 0] {
            body.extend_from_slice(&word.to_le_bytes());
        }
        body.extend_from_slice(&crc.to_le_bytes());
        body.extend_from_slice(&len.to_le_bytes());
        body.extend_from_slice(&len.to_le_bytes());
        body.extend_from_slice(&(name.len() as u16).to_le_bytes());
        body.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(name);
        body.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        // 生成版本、解压版本、标志、存储方式、修改时间、修改日期
        for word in [20_u16, 20, 0, 0, 0, 0] {
            central.extend_from_slice(&word.to_le_bytes());
        }
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        // 扩展长度、注释长度、磁盘号、内部属性
        for word in [0_u16, 0, 0, 0] {
            central.extend_from_slice(&word.to_le_bytes());
        }
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let (cd_offset, cd_len) = (body.len() as u32, central.len() as u32);
    body.extend_from_slice(&central);
    body.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    // 当前磁盘号、中央目录起始磁盘号
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    body.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    body.extend_from_slice(&cd_len.to_le_bytes());
    body.extend_from_slice(&cd_offset.to_le_bytes());
    body.extend_from_slice(&0_u16.to_le_bytes());
    body
}

fn rel_paths(pages: &[crate::db::models::PageItem]) -> Vec<&str> {
    pages.iter().map(|p| p.rel_path.as_str()).collect()
}

#[test]
fn import_archive_decodes_cp437_names() {
    let (root, _paths, db) = tmp_fa("g6-cp437");
    let png = png_bytes(8, 8, [200, 200, 200]);
    // 故意乱序放入；文件名分别是 Shift-JIS 的 001_あ / 002_い / 010_いう 与 GBK 的 003_中文
    let zip = build_legacy_zip(&[
        (b"010_\x82\xA2\x82\xA4.png".as_slice(), &png),
        (b"notes.txt".as_slice(), b"not an image"),
        (b"001_\x82\xA0.png".as_slice(), &png),
        (b"__MACOSX/._001_\x82\xA0.png".as_slice(), &png),
        (b"003_\xD6\xD0\xCE\xC4.png".as_slice(), &png),
        (b"002_\x82\xA2.png".as_slice(), &png),
    ]);
    fs::write(root.join("legacy.cbz"), &zip).unwrap();

    let book = import_archive(&db, &root.join("legacy.cbz"), "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    assert_eq!(rel_paths(&pages), ["001_あ.png", "002_い.png", "003_中文.png", "010_いう.png"], "条目名应按本地编码解码并按自然序排列");
    for p in &pages {
        let payload = read_page_raw(&db, &p.id).unwrap_or_else(|e| panic!("解码后的名字要能取到条目内容 ({}): {e}", p.rel_path));
        assert_eq!(payload.bytes, png);
    }
    assert!(pages.iter().all(|p| p.width == 8 && p.height == 8), "尺寸探测应照常工作");

    // 追加为章节的另一套入口走同一份解码
    let chapter = import_chapter_to_book(&db, book.id.clone(), String::new(), "cbz".into(), vec![root.join("legacy.cbz").to_string_lossy().into_owned()]).unwrap();
    assert!(chapter.title.contains("legacy"));
    let after = list_pages(&db, &book.id).unwrap();
    assert_eq!(after.len(), 8, "整卷 4 页 + 新章节 4 页");
    assert!(after[4..].iter().all(|p| !p.rel_path.contains('\u{FFFD}') && p.rel_path.ends_with(".png")));

    // 解码函数本身：字节是合法 UTF-8 但标志未置时取回 UTF-8 原名，而不是 zip 库的 CP437 结果
    assert_eq!(decode_archive_entry_name("第1页.png".as_bytes(), "Ã§Â¬Â¬1Ã©ÂµÂ.png"), "第1页.png");
    assert_eq!(decode_archive_entry_name(b"plain.png", "plain.png"), "plain.png");
    // GBK 常用字的首字节落在 CP932 的半角片假名区，不能被当成 Shift-JIS 解成半角假名。
    // 「设」的尾字节 E8 在 CP932 里是双字节首字节，会吞掉「定」的首字节，半角假名并不连续
    assert_eq!(decode_archive_entry_name(b"\xC9\xE8\xB6\xA8.png", "x"), "设定.png");
    assert_eq!(decode_archive_entry_name(b"\xCE\xC4\xBC\xFE-\xD0\xC2.png", "x"), "文件-新.png");
    assert_eq!(decode_archive_entry_name(b"\xB5\xDA\x30\x31\xBB\xB0.png", "x"), "第01话.png", "夹着数字的中文名同样按 GBK 解");
    // 全是汉字的日文名仍按 Shift-JIS 解：第01話
    assert_eq!(decode_archive_entry_name(b"\x91\xE6\x30\x31\x98\x62.png", "x"), "第01話.png");
    // Shift-JIS 表外字的字节恰好凑成合法 UTF-8（解出撒玛利亚文区）时不能当成 UTF-8：燿師
    assert_eq!(decode_archive_entry_name(b"\xE0\xA0\x8E\x74.png", "x"), "燿師.png");
    // 既不是 UTF-8 也不是 Shift-JIS / GBK 的字节：保持 zip 库的结果
    assert_eq!(decode_archive_entry_name(&[0xFF, 0xFE, b'.', b'p', b'n', b'g'], "■▌.png"), "■▌.png");
}

#[test]
fn import_rejects_oversized_folder() {
    let (root, _paths, db) = tmp_fa("g6-oversized");
    let dir = root.join("src");
    fs::create_dir_all(&dir).unwrap();
    for i in 0..3 {
        RgbImage::from_pixel(4, 4, Rgb([1, 2, 3])).save(dir.join(format!("{i:02}.png"))).unwrap();
    }
    assert_eq!(MAX_IMPORT_FILES, 20_000, "单次导入的图片数量上限");

    let mut out = Vec::new();
    let err = collect_images_recursive(&dir, 0, &mut HashSet::new(), &mut out, 2)
        .err()
        .expect("超过上限时必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("20,000") || err.to_string().contains("20000"), "提示里要写明上限: {err}");
    assert_eq!(out.len(), 2, "达到上限后不再继续收集");

    // 压缩包条目数走同一个上限
    let png = png_bytes(4, 4, [4, 5, 6]);
    let zip = build_legacy_zip(&[(b"01.png".as_slice(), &png), (b"02.png".as_slice(), &png), (b"03.png".as_slice(), &png)]);
    fs::write(root.join("many.cbz"), &zip).unwrap();
    let mut archive = ZipArchive::new(File::open(root.join("many.cbz")).unwrap()).unwrap();
    assert_eq!(list_archive_images_limited(&mut archive, 3).unwrap().len(), 3);
    let err = list_archive_images_limited(&mut archive, 2).err().expect("条目数超过上限时必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");

    // 未超过上限的导入照常成功：整卷、散图两个入口
    let book = import_folder(&db, &dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(list_pages(&db, &book.id).unwrap().len(), 3);
    let images: Vec<PathBuf> = (0..3).map(|i| dir.join(format!("{i:02}.png"))).collect();
    let loose = import_images(&db, &images, "ja".into(), "skip".into()).unwrap();
    let loose_pages = list_pages(&db, &loose.id).unwrap();
    assert_eq!(loose_pages.len(), 3, "零散图片入口去重排序后仍是 3 页");
    assert!(Path::new(&loose_pages[0].rel_path).is_absolute());
}
