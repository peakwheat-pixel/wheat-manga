use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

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
fn export(source: (u32, u32), disk: (u32, u32), runs: Vec<PdfTextRun>) -> (PathBuf, Document) {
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
    let (root, doc) = export((100, 100), (100, 100), vec![run("ABC", 0.5, 0.5, 20.0, false, 24.0, &[8.0, 12.0, 36.0])]);
    let (glyphs, _, _) = text_layer(&doc);
    assert_eq!(glyphs.iter().map(|g| g.0).collect::<String>(), "ABC");
    for (i, expected_x) in [37.5, 43.5, 52.5].iter().enumerate() {
        assert_close(glyphs[i].1, *expected_x, "第 {i} 字 x");
        assert_close(glyphs[i].2, 37.5, "同一行 y");
        assert_close(glyphs[i].3, 15.0, "字号 20px → 15pt");
    }
    let _ = fs::remove_dir_all(root);
}

/// 落盘图像是源尺寸的 3 倍时，页面框、字号与步进仍按源尺寸换算，选区才能对上画面里的字
#[test]
fn test_r6_p1_05_upscaled_page_keeps_source_coordinate_system() {
    let (root, doc) = export((100, 150), (300, 450), vec![run("你好", 0.1, 0.2, 20.0, false, 24.0, &[20.0, 20.0])]);
    let (glyphs, media, image_size) = text_layer(&doc);
    assert_eq!(image_size, (300, 450), "嵌入图像保持超分分辨率");
    for ((actual, expected), what) in media.iter().zip([0.0, 0.0, 75.0, 112.5]).zip(["llx", "lly", "urx", "ury"]) {
        assert_close(*actual, expected, what);
    }
    assert_close(glyphs[0].1, 7.5, "你.x");
    assert_close(glyphs[0].2, 90.0, "你.y");
    assert_close(glyphs[1].1, 22.5, "好.x");
    assert_close(glyphs[0].3, 15.0, "字号不随超分倍率放大");
    let _ = fs::remove_dir_all(root);
}

/// 竖排按列步进逐字定位；非法或缺失的步进回退等宽；无 advances 字段的旧快照仍可反序列化
#[test]
fn test_r6_p1_05_vertical_step_advances_fallback_and_legacy_snapshot() {
    let runs = vec![
        run("あいう", 0.25, 0.1, 20.0, true, 24.0, &[24.0, 24.0, 24.0]),
        run("DEF", 0.0, 0.8, 20.0, false, 24.0, &[-1.0]),
    ];
    let (root, doc) = export((100, 100), (100, 100), runs);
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
    let _ = fs::remove_dir_all(root);
}
