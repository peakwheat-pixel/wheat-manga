//! G6 审核修复回归（媒体读取部分）：PDF 通道资源闸门（NM-014）、PDF 页号标识解析失败报错（NM-042）、带 Limits 的解码（NM-046）。

use std::path::Path;

use lopdf::{dictionary, Document, Stream};

use crate::error::AppError;
use crate::media::image_limits::decode_bounded;
use crate::media::importer::import_pdf;
use crate::media::pdf_budget::{check_file_size, check_stream_budget, MAX_GSTATE_DEPTH, MAX_PDF_FILE_BYTES};
use crate::media::reader::read_pdf_page_image;
use crate::tests_final_audit::{png_bytes, tmp_fa};

/// 存一份「单整页位图」PDF（FlateDecode 的 RGB 8bpc 图像铺满页面），图像声明尺寸与像素数据由调用方给
fn save_single_image_pdf(path: &Path, width: i64, height: i64, box_size: (i64, i64), pixels: &[u8], content_ops: &[u8]) {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => width, "Height" => height,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
        },
        pixels.to_vec(),
    );
    let _ = image.compress();
    let image_id = doc.add_object(image);
    let resources = doc.add_object(dictionary! { "XObject" => dictionary! { "Im0" => image_id } });
    let contents = doc.add_object(Stream::new(dictionary! {}, content_ops.to_vec()));
    let (box_w, box_h) = box_size;
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), box_w.into(), box_h.into()],
        "Resources" => resources, "Contents" => contents
    });
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.objects.insert(pages_id, dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into());
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

#[test]
fn pdf_rejects_decompression_bomb() {
    let (root, _paths, db) = tmp_fa("g6-pdf-bomb");
    let import = |name: &str, width: i64, height: i64, box_size: (i64, i64), pixels: &[u8]| {
        let path = root.join(name);
        let ops = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q", box_size.0, box_size.1);
        save_single_image_pdf(&path, width, height, box_size, pixels, ops.as_bytes());
        import_pdf(&db, &path, "ja".into(), "skip".into())
    };

    // 正常的单整页位图照常导入（闸门不能误伤）
    import("normal.pdf", 8, 8, (8, 8), &vec![200_u8; 8 * 8 * 3]).unwrap();

    // 声明 65535×65535、内容流极小：在解压之前就按声明尺寸拒绝
    let err = import("bomb-max.pdf", 65535, 65535, (1, 1), &[0_u8; 1024])
        .err()
        .expect("超过像素上限的图像流必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");

    // 声明尺寸在 128MP 以内，但预估解压输出与压缩后的流长度之比高得不正常：同样在解压前拒绝
    let err = import("bomb-ratio.pdf", 8000, 10000, (4, 5), &[0_u8; 1024])
        .err()
        .expect("压缩比异常的图像流必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
    assert!(err.to_string().contains("解压炸弹"), "{err}");

    // 整档大小上限
    assert!(check_file_size(MAX_PDF_FILE_BYTES).is_ok());
    assert!(matches!(check_file_size(MAX_PDF_FILE_BYTES + 1), Err(AppError::Validation(_))));
}

/// 压缩比上限与 Deflate 的极限压缩比（约 1032 倍）之间留有余量：大面积纯色的图像流压缩比可以逼近极限，不能被误判成炸弹
#[test]
fn pdf_compression_ratio_threshold_leaves_room_above_deflate_limit() {
    // 预估解压输出 12,000,000 字节（2000×2000、RGB、8bpc）；压缩比 = 该值除以压缩后的流长度
    let (rgb, w, h, bpc) = (Some("DeviceRGB"), 2000, 2000, 8);
    assert!(check_stream_budget(1, w, h, bpc, rgb, 11_428).is_ok(), "压缩比 1050 应放行");
    assert!(check_stream_budget(1, w, h, bpc, rgb, 10_900).is_ok(), "压缩比 1100 恰在上限，应放行");
    let err = check_stream_budget(1, w, h, bpc, rgb, 10_899).unwrap_err();
    assert!(err.to_string().contains("压缩比约 1101 倍"), "{err}");
}

#[test]
fn pdf_page_bad_rel_path_is_error() {
    let (root, _paths, _db) = tmp_fa("g6-pdf-relpath");
    let missing = root.join("__no_such_pdf__.pdf");
    let path = missing.to_string_lossy().into_owned();
    for bad in ["", "page:", "page:abc", "page:+3", "page:3x", "3", "page: 7"] {
        let err = read_pdf_page_image(&path, bad).err().unwrap_or_else(|| panic!("无效的页号标识 {bad:?} 必须报错而不是退回第 1 页"));
        assert!(matches!(err, AppError::Validation(_)), "{bad:?} -> {err:?}");
    }
    // 合法页号不受影响：文件读不到时照常回落到占位图，且是所请求的那一页
    let fallback = read_pdf_page_image(&path, "page:7").unwrap();
    assert!(String::from_utf8_lossy(&fallback.bytes).contains("PDF 第 7 页"));
}

#[test]
fn pdf_q_nesting_is_bounded() {
    let (root, _paths, db) = tmp_fa("g6-pdf-qdepth");
    let png = vec![200_u8; 8 * 8 * 3];
    // 内容流：n 个 q，一次整页 Do，再逐个 Q 收尾
    let ops = |n: usize| format!("{}8 0 0 8 0 0 cm /Im0 Do {}", "q ".repeat(n), "Q ".repeat(n)).into_bytes();
    let ok_path = root.join("q-ok.pdf");
    save_single_image_pdf(&ok_path, 8, 8, (8, 8), &png, &ops(MAX_GSTATE_DEPTH));
    import_pdf(&db, &ok_path, "ja".into(), "skip".into()).unwrap();

    let deep_path = root.join("q-deep.pdf");
    save_single_image_pdf(&deep_path, 8, 8, (8, 8), &png, &ops(MAX_GSTATE_DEPTH + 1));
    let err = import_pdf(&db, &deep_path, "ja".into(), "skip".into())
        .err()
        .expect("图形状态嵌套过深的内容流必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
}

#[test]
fn decode_bounded_rejects_oversized_declared_size() {
    let decoded = decode_bounded(&png_bytes(8, 8, [1, 2, 3])).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (8, 8));

    // 文件头声明 20000×10000（200MP）：不需要有效像素数据，在解码前就该被拒绝
    let mut fake = b"\x89PNG\r\n\x1a\n".to_vec();
    fake.extend_from_slice(&13_u32.to_be_bytes());
    fake.extend_from_slice(b"IHDR");
    fake.extend_from_slice(&20_000_u32.to_be_bytes());
    fake.extend_from_slice(&10_000_u32.to_be_bytes());
    fake.extend_from_slice(&[8, 2, 0, 0, 0]);
    fake.extend_from_slice(&[0; 4]);
    let err = decode_bounded(&fake).err().expect("超过 128MP 的声明尺寸必须拒绝");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");

    let err = decode_bounded(b"not an image").err().expect("非图片数据必须报错");
    assert!(matches!(err, AppError::Validation(_)), "{err:?}");
}
