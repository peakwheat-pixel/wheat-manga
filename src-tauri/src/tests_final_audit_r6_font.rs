use std::fs;

use image::{ImageFormat, Rgb, RgbImage};
use lopdf::Document;

use crate::export::pdf_builder::{build_searchable_pdf_to_file, PdfPageSource};
use crate::export::pdf_font::build_minimal_ttf;
use crate::export::pdf_text::PdfTextRun;
use crate::tests_final_audit::tmp_fa;

type Table = ([u8; 4], u32, usize, usize);

fn be16(d: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([d[at], d[at + 1]])
}

fn be32(d: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn i16(d: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([d[at], d[at + 1]])
}

/// OpenType 表校验和：数据按需补零到 4 字节倍数后逐字累加
fn checksum(mut data: Vec<u8>) -> u32 {
    data.resize(data.len().div_ceil(4) * 4, 0);
    data.chunks_exact(4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).fold(0, u32::wrapping_add)
}

/// 按 OpenType 规范逐项核验字体程序：独立于生成端的第二套解析。返回字形数
fn validate_sfnt(ttf: &[u8]) -> u16 {
    let tag_name = |tag: &[u8; 4]| String::from_utf8_lossy(tag).into_owned();
    assert_eq!(be32(ttf, 0), 0x0001_0000, "sfntVersion");
    let num_tables = be16(ttf, 4) as usize;
    let pow2 = 1_usize << num_tables.ilog2();
    assert_eq!(be16(ttf, 6) as usize, pow2 * 16, "searchRange");
    assert_eq!(be16(ttf, 8) as usize, num_tables.ilog2() as usize, "entrySelector");
    assert_eq!(be16(ttf, 10) as usize, num_tables * 16 - pow2 * 16, "rangeShift");

    let mut tables: Vec<Table> = (0..num_tables)
        .map(|i| {
            let at = 12 + i * 16;
            (ttf[at..at + 4].try_into().unwrap(), be32(ttf, at + 4), be32(ttf, at + 8) as usize, be32(ttf, at + 12) as usize)
        })
        .collect();
    assert!(tables.windows(2).all(|w| w[0].0 < w[1].0), "表目录须按 tag 升序且不重复");
    for (tag, declared, offset, len) in &tables {
        let name = tag_name(tag);
        assert_eq!(offset % 4, 0, "{name} 偏移未 4 字节对齐");
        assert!(offset + len <= ttf.len(), "{name} 越界");
        let mut body = ttf[*offset..*offset + *len].to_vec();
        if tag == b"head" {
            // 规范：计算 head 自身的校验和时 checkSumAdjustment 视为 0
            body[8..12].fill(0);
        }
        assert_eq!(checksum(body), *declared, "{name} 校验和");
    }
    assert_eq!(checksum(ttf.to_vec()), 0xB1B0_AFBA, "整个字体文件的校验和");

    let mut table = |tag: &[u8; 4]| -> (usize, usize) {
        let idx = tables.iter().position(|t| &t.0 == tag).unwrap_or_else(|| panic!("缺少表 {}", tag_name(tag)));
        let (_, _, offset, len) = tables.remove(idx);
        (offset, len)
    };

    let (head, head_len) = table(b"head");
    assert_eq!(head_len, 54);
    assert_eq!(be32(ttf, head + 12), 0x5F0F_3CF5, "magicNumber");
    let units_per_em = be16(ttf, head + 18);
    assert!((16..=16384).contains(&units_per_em), "unitsPerEm");
    let loca_long = match i16(ttf, head + 50) {
        0 => false,
        1 => true,
        other => panic!("非法 indexToLocFormat {other}"),
    };

    let (maxp, maxp_len) = table(b"maxp");
    assert_eq!(be32(ttf, maxp), 0x0001_0000, "maxp 版本 1.0");
    assert_eq!(maxp_len, 32, "maxp 1.0 长度");
    let num_glyphs = be16(ttf, maxp + 4);
    assert!(num_glyphs >= 1, "numGlyphs");
    assert!([1, 2].contains(&be16(ttf, maxp + 14)), "maxZones 只能为 1 或 2");

    let (hhea, hhea_len) = table(b"hhea");
    assert_eq!(hhea_len, 36);
    let num_hmetrics = be16(ttf, hhea + 34) as usize;
    assert!((1..=num_glyphs as usize).contains(&num_hmetrics), "numberOfHMetrics");
    let (hmtx, hmtx_len) = table(b"hmtx");
    assert_eq!(hmtx_len, 4 + (num_glyphs as usize - num_hmetrics) * 2, "hmtx 长度");
    assert_eq!(be16(ttf, hmtx), units_per_em, "字宽与 /DW 1000 一致");

    let (loca, loca_len) = table(b"loca");
    let (unit, width) = if loca_long { (1_usize, 4) } else { (2, 2) };
    assert_eq!(loca_len, (num_glyphs as usize + 1) * width, "loca 长度");
    let offsets: Vec<usize> = (0..=num_glyphs as usize)
        .map(|i| if loca_long { be32(ttf, loca + i * 4) as usize } else { be16(ttf, loca + i * 2) as usize * unit })
        .collect();
    assert!(offsets.windows(2).all(|w| w[0] <= w[1]), "loca 偏移须单调不减");
    let (glyf, glyf_len) = table(b"glyf");
    for span in offsets.windows(2) {
        assert!(span[1] - span[0] >= 14, "每个检索字形需要有效轮廓");
        let start = glyf + span[0];
        assert_eq!(i16(ttf, start), 1);
        assert_eq!(be16(ttf, start + 10), 3);
    }
    assert_eq!(offsets[num_glyphs as usize], glyf_len, "loca 末项须等于 glyf 长度");

    let (os2, os2_len) = table(b"OS/2");
    let expected = match be16(ttf, os2) {
        0 => 78,
        1 => 86,
        2..=4 => 96,
        5 => 100,
        other => panic!("未知的 OS/2 版本 {other}"),
    };
    assert_eq!(os2_len, expected, "OS/2 版本与表长须匹配");
    assert!(be16(ttf, os2 + 64) <= be16(ttf, os2 + 66), "usFirstCharIndex ≤ usLastCharIndex");
    assert_eq!((i16(ttf, os2 + 68), i16(ttf, os2 + 70)), (i16(ttf, hhea + 4), i16(ttf, hhea + 6)), "排版升降部须与 hhea 一致");

    let (name, name_len) = table(b"name");
    let count = be16(ttf, name + 2) as usize;
    let storage = be16(ttf, name + 4) as usize;
    assert_eq!((be16(ttf, name), storage), (0, 6 + 12 * count), "name 格式 0，字符串区紧跟记录表");
    let mut name_ids = Vec::new();
    for i in 0..count {
        let record = name + 6 + i * 12;
        assert_eq!((be16(ttf, record), be16(ttf, record + 2)), (3, 1), "Windows 平台 UTF-16 记录");
        let (len, offset) = (be16(ttf, record + 8) as usize, be16(ttf, record + 10) as usize);
        assert_eq!(len % 2, 0, "UTF-16 字符串长度为偶数");
        assert!(storage + offset + len <= name_len, "名称字符串越界");
        name_ids.push(be16(ttf, record + 6));
    }
    assert_eq!(name_ids, vec![1, 4, 6], "族名 / 全名 / PostScript 名");

    let (cmap, _) = table(b"cmap");
    assert_eq!((be16(ttf, cmap), be16(ttf, cmap + 2)), (0, 1));
    assert_eq!((be16(ttf, cmap + 4), be16(ttf, cmap + 6)), (3, 1), "Windows BMP 子表");
    let sub = cmap + be32(ttf, cmap + 8) as usize;
    assert_eq!((be16(ttf, sub), be16(ttf, sub + 6)), (4, 2), "格式 4，仅末段");
    assert_eq!(be16(ttf, sub + 14), 0xFFFF, "末段结束码 0xFFFF");
    assert_eq!(i16(ttf, sub + 20), 1, "末段 idDelta = 1 → 映射到 .notdef");
    let (post, post_len) = table(b"post");
    assert_eq!((be32(ttf, post), post_len), (0x0003_0000, 32), "post 3.0");
    assert!(tables.is_empty(), "存在未核验的表: {:?}", tables.iter().map(|t| tag_name(&t.0)).collect::<Vec<_>>());
    num_glyphs
}

/// 导出时实际嵌入 PDF 的字体程序同样要通过校验，且 CIDToGIDMap 与字形数严格对齐
#[test]
fn test_r6_p1_04_embedded_font_program_conforms_to_opentype() {
    for glyphs in [1_u16, 2, 300, 1000] {
        assert_eq!(validate_sfnt(&build_minimal_ttf(glyphs)), glyphs);
    }

    let (root, _paths, _db) = tmp_fa("r6-font");
    let out = root.join("font.pdf");
    let mut image = Vec::new();
    RgbImage::from_pixel(32, 32, Rgb([255, 255, 255])).write_to(&mut std::io::Cursor::new(&mut image), ImageFormat::Png).unwrap();
    let text = "字体甲乙丙丁戊己庚辛壬";
    build_searchable_pdf_to_file(&[PdfPageSource {
        page_id: "p".into(), source_width: 32, source_height: 32, image_path: None,
        image_bytes: image, regions: Vec::new(),
        text_runs: Some(vec![PdfTextRun {
            text: text.into(), x: 0.1, y: 0.1, font_size: 8.0, rotation: 0.0, vertical: false, step_y: 10.0,
            advances: vec![8.0; text.chars().count()],
        }]),
    }], &out, true).unwrap();

    let doc = Document::load(&out).unwrap();
    let font_ref = doc.objects.values().find_map(|o| o.as_dict().ok().and_then(|d| d.get(b"FontFile2").ok()?.as_reference().ok())).unwrap();
    let font = doc.get_object(font_ref).unwrap().as_stream().unwrap();
    let ttf = font.decompressed_content().unwrap_or_else(|_| font.content.clone());
    assert_eq!(font.dict.get(b"Length1").unwrap().as_i64().unwrap() as usize, ttf.len(), "/Length1 须等于解压后的字体长度");
    let num_glyphs = validate_sfnt(&ttf);
    // CID 0 为 .notdef；空格（词间距）先于正文登记，之后是正文全部字符
    assert_eq!(num_glyphs as usize, text.chars().count() + 2);

    let map_ref = doc.objects.values().find_map(|o| o.as_dict().ok().and_then(|d| d.get(b"CIDToGIDMap").ok()?.as_reference().ok())).unwrap();
    let map_stream = doc.get_object(map_ref).unwrap().as_stream().unwrap();
    let map = map_stream.decompressed_content().unwrap_or_else(|_| map_stream.content.clone());
    assert_eq!(map.len(), num_glyphs as usize * 2, "CIDToGIDMap 须覆盖 CID 0..=max_cid");
    let gids: Vec<u16> = map.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
    assert!(gids.iter().enumerate().all(|(cid, gid)| cid as u16 == *gid), "Identity 映射");
    let _ = fs::remove_dir_all(root);
}
