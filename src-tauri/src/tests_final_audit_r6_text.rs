use std::collections::HashMap;
use std::fs;
use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage};
use lopdf::content::Content;
use lopdf::{Document, Object};
use serde_json::json;

use crate::db::repo_books::list_pages;
use crate::export::pdf_text::PdfTextRun;
use crate::export::{BeginExportInput, ExportManager};
use crate::media::importer::import_folder;
use crate::tests_final_audit::tmp_fa;

fn white_png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    RgbImage::from_pixel(w, h, Rgb([255, 255, 255])).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
    out
}

fn run(text: &str, x: f32, y: f32, font_size: f32, vertical: bool, step_y: f32, advances: &[f32]) -> PdfTextRun {
    PdfTextRun {
        text: text.into(), x, y, font_size, rotation: 0.0, vertical, step_y, advances: advances.to_vec(),
    }
}

/// 走完整导出会话写出一页双层 PDF。`source` 是排版快照所在的源位图尺寸，`disk` 是落盘图像的实际像素尺寸
/// （两者不同即模拟超分：超分只放大像素，不改变排版坐标系）
fn export(source: (u32, u32), disk: (u32, u32), runs: Vec<PdfTextRun>) -> (crate::tests::TempDirGuard, Document) {
    let (root, _paths, db) = tmp_fa("r6-text");
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("01.png"), white_png(source.0, source.1)).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = &list_pages(&db, &book.id).unwrap()[0];
    let out = root.join("out.pdf");
    let mgr = ExportManager::new();
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id, export_format: "pdf".into(), image_format: "png".into(),
        output_path: out.to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    mgr.set_page_text(&db, &sid, 0, page.id.clone(), runs).unwrap();
    mgr.append_page(&db, &sid, 0, page.id.clone(), source.0, source.1, white_png(disk.0, disk.1), None).unwrap();
    mgr.finalize_session(&db, &sid).unwrap();
    (root, Document::load(&out).unwrap())
}

fn number(obj: &Object) -> f32 {
    obj.as_float().map(f32::from).unwrap_or_else(|_| obj.as_i64().map(|v| v as f32).unwrap_or(f32::NAN))
}

/// 文本层逐字信息 `(字符, x, y, 字号)`，连同页面框与嵌入图像的像素尺寸
fn text_layer(doc: &Document) -> (Vec<(char, f32, f32, f32)>, Vec<f32>, (i64, i64)) {
    let mut cid_to_char = HashMap::new();
    for obj in doc.objects.values() {
        let Ok(stream) = obj.as_stream() else { continue };
        let raw = stream.decompressed_content().unwrap_or_else(|_| stream.content.clone());
        for line in String::from_utf8_lossy(&raw).lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 2 && parts[0].starts_with('<') && parts[1].starts_with('<') {
                let cid = u16::from_str_radix(parts[0].trim_matches(['<', '>']), 16).unwrap_or(0);
                let hex = parts[1].trim_matches(['<', '>']);
                let units: Vec<u16> = (0..hex.len()).step_by(4).filter_map(|i| u16::from_str_radix(&hex[i..i + 4], 16).ok()).collect();
                cid_to_char.insert(cid, char::decode_utf16(units).next().and_then(|c| c.ok()).unwrap_or('\u{FFFD}'));
            }
        }
    }
    let page_id = doc.get_pages()[&1];
    let page = doc.get_dictionary(page_id).unwrap();
    let media: Vec<f32> = page.get(b"MediaBox").unwrap().as_array().unwrap().iter().map(number).collect();
    // 页面对象: /Resources << /XObject << /Im0 ... >> ... >>，图像本身是流对象
    let xobjects = page.get(b"Resources").unwrap().as_dict().unwrap().get(b"XObject").unwrap().as_dict().unwrap();
    let image_id = xobjects.get(b"Im0").unwrap().as_reference().unwrap();
    let image = &doc.get_object(image_id).unwrap().as_stream().unwrap().dict;
    let image_size = (image.get(b"Width").unwrap().as_i64().unwrap(), image.get(b"Height").unwrap().as_i64().unwrap());

    let content = Content::decode(&doc.get_page_content(page_id).unwrap()).unwrap();
    let (mut font_size, mut x, mut y) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut glyphs = Vec::new();
    for op in &content.operations {
        match op.operator.as_str() {
            "Tf" => font_size = number(&op.operands[1]),
            "Tm" => {
                x = number(&op.operands[4]);
                y = number(&op.operands[5]);
            }
            "Tj" => {
                if let Object::String(bytes, _) = &op.operands[0] {
                    for pair in bytes.chunks_exact(2) {
                        glyphs.push((cid_to_char[&u16::from_be_bytes([pair[0], pair[1]])], x, y, font_size));
                    }
                }
            }
            _ => {}
        }
    }
    (glyphs, media, image_size)
}

fn assert_close(actual: f32, expected: f32, what: &str) {
    assert!((actual - expected).abs() < 0.02, "{what}: 实际 {actual}，期望 {expected}");
}

/// 横排逐字绝对定位：步进取自排版引擎的逐字度量，不等宽的字符不再按整行等宽推进
#[test]
fn test_r6_p1_05_horizontal_glyph_positions_follow_measured_advances() {
    // 字宽依次 8 / 12 / 36px：若退回「每字前进一个字号（15pt）」，三个字位会落到 37.5 / 52.5 / 67.5
    let (_root, doc) = export((100, 100), (100, 100), vec![run("ABC", 0.5, 0.5, 20.0, false, 24.0, &[8.0, 12.0, 36.0])]);
    let (glyphs, _, _) = text_layer(&doc);
    assert_eq!(glyphs.iter().map(|g| g.0).collect::<String>(), "ABC");
    for (i, expected_x) in [37.5, 43.5, 52.5].iter().enumerate() {
        assert_close(glyphs[i].1, *expected_x, "第 {i} 字 x");
        assert_close(glyphs[i].2, 37.5, "同一行 y");
        assert_close(glyphs[i].3, 15.0, "字号 20px → 15pt");
    }
}

/// 落盘图像是源尺寸的 3 倍时，页面框、字号与步进仍按源尺寸换算，选区才能对上画面里的字
#[test]
fn test_r6_p1_05_upscaled_page_keeps_source_coordinate_system() {
    let (_root, doc) = export((100, 150), (300, 450), vec![run("你好", 0.1, 0.2, 20.0, false, 24.0, &[20.0, 20.0])]);
    let (glyphs, media, image_size) = text_layer(&doc);
    assert_eq!(image_size, (300, 450), "嵌入图像保持超分分辨率");
    for ((actual, expected), what) in media.iter().zip([0.0, 0.0, 75.0, 112.5]).zip(["llx", "lly", "urx", "ury"]) {
        assert_close(*actual, expected, what);
    }
    assert_close(glyphs[0].1, 7.5, "你.x");
    assert_close(glyphs[0].2, 90.0, "你.y");
    assert_close(glyphs[1].1, 22.5, "好.x");
    assert_close(glyphs[0].3, 15.0, "字号不随超分倍率放大");
}

/// 竖排按列步进逐字定位；非法或缺失的步进回退等宽；无 advances 字段的旧快照仍可反序列化
#[test]
fn test_r6_p1_05_vertical_step_advances_fallback_and_legacy_snapshot() {
    let runs = vec![
        run("あいう", 0.25, 0.1, 20.0, true, 24.0, &[24.0, 24.0, 24.0]),
        run("DEF", 0.0, 0.8, 20.0, false, 24.0, &[-1.0]),
    ];
    let (_root, doc) = export((100, 100), (100, 100), runs);
    let (glyphs, _, _) = text_layer(&doc);
    assert_eq!(glyphs.iter().map(|g| g.0).collect::<String>(), "あいうDEF");
    // 列锚点向左偏半个字号，字沿 y 轴每步 24px → 18pt
    for (i, expected_y) in [67.5, 49.5, 31.5].iter().enumerate() {
        assert_close(glyphs[i].1, 11.25, "竖排列 x");
        assert_close(glyphs[i].2, *expected_y, "竖排第 {i} 字 y");
    }
    // advances 仅 1 项且为负：三个字全部回退为每字前进一个字号（20px → 15pt）
    assert_close(glyphs[3].2, 15.0, "D.y");
    for (i, expected_x) in [0.0, 15.0, 30.0].iter().enumerate() {
        assert_close(glyphs[3 + i].1, *expected_x, "回退步进第 {i} 字 x");
    }

    let legacy: PdfTextRun = serde_json::from_value(json!({
        "text": "A", "x": 0.0, "y": 0.0, "font_size": 10.0, "rotation": 0.0, "vertical": false, "step_y": 12.0,
    })).unwrap();
    assert!(legacy.advances.is_empty(), "缺少 advances 的旧快照应可反序列化");
}

/// 完全落在页面外的字不进入文本层，也不被钳到页边；部分越界的字保持真实位置
#[test]
fn test_r7_p2_f_off_page_glyphs_are_dropped_instead_of_clamped() {
    // 100px 页面宽 75pt，每字步进 20px = 15pt：前 5 个字恰好排满页宽，后 2 个字完全在页外
    let (_root, doc) = export(
        (100, 100),
        (100, 100),
        vec![run("一二三四五六七", 0.0, 0.2, 16.0, false, 20.0, &[20f32; 7])],
    );
    let (glyphs, _, _) = text_layer(&doc);
    assert_eq!(glyphs.iter().map(|g| g.0).collect::<String>(), "一二三四五");
    assert_close(glyphs[4].1, 60.0, "第 5 字保持真实位置");

    // 倒置文字的基线起点可以略低于页面下沿而字身仍在页内：不得被钳到页边；再低就完全在页外
    let upside_down = |text: &str, below: f32| PdfTextRun {
        text: text.into(), x: 0.5, y: (75.0 + below) / 75.0, font_size: 16.0, rotation: 180.0, vertical: false,
        step_y: 20.0, advances: vec![20.0],
    };
    let (_root2, doc) = export((100, 100), (100, 100), vec![upside_down("甲", 1.6), upside_down("乙", 5.0)]);
    let (glyphs, _, _) = text_layer(&doc);
    assert_eq!(glyphs.iter().map(|g| g.0).collect::<String>(), "甲");
    assert_close(glyphs[0].2, -1.6, "部分越界的字保持真实位置");
}

/// 开发期真实阅读器门禁。只在显式运行该测试时调用 Python，不进入应用。
/// 文件名即用例名，期望文本见 `tools/check_pdf_search.py`
#[test]
#[ignore = "需要开发环境安装 pymupdf 和 pypdfium2"]
fn pdf_search_reader_gate() {
    let evenly = |text: &str, px: f32| vec![px; text.chars().count()];
    // (用例名, 源位图尺寸, 排版快照)。期望文本必须落在页面之内：完全在页外的字不进入文本层
    let cases: Vec<(&str, (u32, u32), Vec<PdfTextRun>)> = vec![
        ("mixed-horizontal", (200, 200), vec![run("中A𠮷", 0.1, 0.5, 16.0, false, 16.0, &[16., 10., 16.])]),
        ("vertical", (200, 200), vec![run("日本語縦書き", 0.5, 0.1, 14.0, true, 16.0, &evenly("日本語縦書き", 16.0))]),
        ("rotated", (200, 200), vec![PdfTextRun {
            text: "旋转译文ABC".into(), x: 0.2, y: 0.6, font_size: 14.0, rotation: 30.0, vertical: false,
            step_y: 16.0, advances: evenly("旋转译文ABC", 14.0),
        }]),
        ("long", (400, 200), vec![
            run("这是一段较长的中文译文，用来确认逐字定位之后仍然可以整段检索。", 0.05, 0.2, 9.0, false, 12.0, &evenly("这是一段较长的中文译文，用来确认逐字定位之后仍然可以整段检索。", 9.0)),
            run("第二行含扩展汉字𠮷与表情😀", 0.05, 0.45, 9.0, false, 12.0, &evenly("第二行含扩展汉字𠮷与表情😀", 9.0)),
        ]),
        // 文字延伸出页面：只有页内的字进入文本层，检索不得命中画面之外的内容
        ("overflow", (100, 100), vec![run("页内一二三四五六", 0.0, 0.2, 16.0, false, 20.0, &[20f32; 8])]),
    ];
    let mut samples = Vec::new();
    let mut roots = Vec::new();
    for (name, source, runs) in cases {
        let (root, _) = export(source, (source.0 * 2, source.1 * 2), runs);
        let pdf = root.join(format!("{name}.pdf"));
        fs::rename(root.join("out.pdf"), &pdf).unwrap();
        roots.push(root);
        samples.push(pdf);
    }
    let status = std::process::Command::new("python").arg("-B")
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/check_pdf_search.py"))
        .args(&samples).output().unwrap();
    if !status.status.success() {
        // 样本所在的临时目录会随 guard 一起被清掉：先把它们复制到固定位置，再报告那里
        let keep = std::env::temp_dir().join("nmv2-pdf-search-samples");
        let _ = fs::create_dir_all(&keep);
        for pdf in &samples {
            let _ = fs::copy(pdf, keep.join(pdf.file_name().unwrap()));
        }
        panic!(
            "阅读器未能检索全部用例，样本已复制到 {}\n{}",
            keep.display(),
            String::from_utf8_lossy(&status.stderr)
        );
    }
    let _roots = roots;
}
