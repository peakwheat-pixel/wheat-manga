//! G6 审核修复回归（字体部分）：同一族名的多个字重靠子族名区分（NM-045）。

use std::collections::HashSet;
use std::fs;

use crate::media::font_meta::{parse_font_names_from_bytes, FontNames};
use crate::media::fonts::collect_dir_fonts;
use crate::tests_final_audit::tmp_fa;

/// 手工拼一份只含 name 表的最小 sfnt，记录为 (nameID, 文本)；每条都是 Windows 平台的 UTF-16BE 记录
fn font_with_names(records: &[(u16, &str)]) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut table = Vec::new();
    // format、记录数；字符串区紧跟记录区
    table.extend_from_slice(&0_u16.to_be_bytes());
    table.extend_from_slice(&(records.len() as u16).to_be_bytes());
    table.extend_from_slice(&((6 + records.len() * 12) as u16).to_be_bytes());
    for (nid, text) in records {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        // platformID=3、encodingID=1、languageID=0x0409
        for word in [3_u16, 1, 0x0409, *nid, utf16.len() as u16, strings.len() as u16] {
            table.extend_from_slice(&word.to_be_bytes());
        }
        strings.extend_from_slice(&utf16);
    }
    table.extend_from_slice(&strings);

    // sfnt 头 + 一条表目录记录（name 表紧跟其后）
    let mut buf = vec![0_u8; 12 + 16];
    buf[0..4].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
    buf[4..6].copy_from_slice(&1_u16.to_be_bytes());
    buf[12..16].copy_from_slice(b"name");
    buf[20..24].copy_from_slice(&((12 + 16) as u32).to_be_bytes());
    buf[24..28].copy_from_slice(&(table.len() as u32).to_be_bytes());
    buf.extend_from_slice(&table);
    buf
}

#[test]
fn font_names_keep_subfamily_to_tell_weights_apart() {
    // RIBBI 命名：族名（nameID=1 / 16）相同，靠子族名（nameID=2）区分字重
    let regular = parse_font_names_from_bytes(&font_with_names(&[(1, "Comic Sans"), (2, "Regular"), (16, "Comic Sans"), (17, "Regular")])).unwrap();
    let bold = parse_font_names_from_bytes(&font_with_names(&[(1, "Comic Sans"), (2, "Bold"), (16, "Comic Sans"), (17, "Bold")])).unwrap();
    assert_eq!(regular.family, "Comic Sans");
    assert_eq!(bold.family, "Comic Sans", "CSS family 仍是族名，不随字重变化");
    assert_eq!(regular.display_name(), "Comic Sans");
    assert_eq!(bold.display_name(), "Comic Sans Bold");

    // 旧式命名（没有 nameID=16）：族名取 nameID=1；没有 nameID=2 时子族名取 nameID=17
    let legacy = parse_font_names_from_bytes(&font_with_names(&[(1, "Legacy Hei"), (17, "Medium")])).unwrap();
    assert_eq!(legacy, FontNames { family: "Legacy Hei".into(), subfamily: "Medium".into() });
    assert_eq!(legacy.display_name(), "Legacy Hei Medium");

    // 只有族名、或根本不是字体文件
    assert_eq!(parse_font_names_from_bytes(&font_with_names(&[(1, "Only Family")])).unwrap().display_name(), "Only Family");
    assert!(parse_font_names_from_bytes(b"NOT_A_FONT_FILE").is_none());
}

#[test]
fn font_scan_lists_each_weight_separately() {
    let (root, _paths, _db) = tmp_fa("g6-font-weights");
    let dir = root.join("fonts");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a-regular.ttf"), font_with_names(&[(1, "Comic Sans"), (2, "Regular"), (16, "Comic Sans")])).unwrap();
    fs::write(dir.join("a-bold.ttf"), font_with_names(&[(1, "Comic Sans"), (2, "Bold"), (16, "Comic Sans")])).unwrap();
    fs::write(dir.join("broken.ttf"), b"NOT_A_FONT_FILE").unwrap();

    // 不依赖本机装了哪些字体：直接按系统字体规则扫描临时目录
    let mut fonts = collect_dir_fonts(&dir, "system", &["ttf", "otf", "ttc"], &mut HashSet::new());
    fonts.sort_by(|a, b| a.filename.cmp(&b.filename));
    assert_eq!(fonts.len(), 3, "同族的两个字重与读不出名字的文件都要单独列出");
    assert_eq!(fonts.iter().map(|f| f.display_name.as_str()).collect::<Vec<_>>(), ["Comic Sans Bold", "Comic Sans", "broken"]);
    assert_eq!(fonts[0].name, "Comic Sans");
    assert_eq!(fonts[1].name, "Comic Sans");
    // 读不出族名的文件退回文件名
    assert_eq!((fonts[2].name.as_str(), fonts[2].filename.as_str()), ("broken", "broken.ttf"));

    // 外置字体的显示名与 name 相同
    let custom = collect_dir_fonts(&dir, "custom", &["ttf", "otf", "ttc"], &mut HashSet::new());
    assert!(custom.iter().all(|f| f.display_name == f.name), "{custom:?}");
}
