use std::fs::{self, File};
use std::path::Path;

use image::{Rgb, RgbImage};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use crate::db::repo_books::list_pages;
use crate::error::AppResult;
use crate::export::pdf_writer::PdfStreamWriter;
use crate::media::importer::import_pdf;
use crate::media::pdf_raster::extract_pdf_page_raster;
use crate::tests_final_audit::tmp_fa;

/// 单页 PDF 的构造参数：一幅 RGB 图像经内容流绘出
pub(crate) struct PageSpec<'a> {
    media_box: [i64; 4],
    pub(crate) ops: &'a [u8],
    image_size: [i64; 2],
    /// XObject 字典里登记的资源名（内容流一律写 `/Im0 Do`）
    pub(crate) resource_name: &'a str,
    pub(crate) page_extra: Dictionary,
    /// 追加到图像 XObject 字典里的键（/Decode、/SMask 等）
    image_extra: Dictionary,
    /// 用 Form XObject 顶替图像资源
    form_instead: bool,
    /// MediaBox 与 Resources 挂在 Parent 节点上，由页面继承
    pub(crate) inherit_from_parent: bool,
}

impl PageSpec<'_> {
    pub(crate) fn new(media_box: [i64; 4], ops: &[u8], image_size: [i64; 2]) -> PageSpec<'_> {
        PageSpec {
            media_box,
            ops,
            image_size,
            resource_name: "Im0",
            page_extra: Dictionary::new(),
            image_extra: Dictionary::new(),
            form_instead: false,
            inherit_from_parent: false,
        }
    }
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 160, 0];

/// 8×8 的页面上满幅绘出一幅 8×8 图像
pub(crate) fn square_page(ops: &[u8]) -> PageSpec<'_> {
    PageSpec::new([0, 0, 8, 8], ops, [8, 8])
}

/// 左上角红、右上角绿、其余白：足以辨别旋转方向
fn sample_image([w, h]: [i64; 2]) -> RgbImage {
    let mut img = RgbImage::from_pixel(w as u32, h as u32, Rgb([255, 255, 255]));
    img.put_pixel(0, 0, Rgb(RED));
    img.put_pixel(w as u32 - 1, 0, Rgb(GREEN));
    img
}

fn rect(values: [i64; 4]) -> Object {
    values.iter().map(|v| Object::from(*v)).collect::<Vec<_>>().into()
}

pub(crate) fn build_pdf(path: &Path, spec: &PageSpec) -> Document {
    let mut d = Document::with_version("1.5");
    let pages_id = d.new_object_id();
    let [w, h] = spec.image_size;
    let xobject_id = if spec.form_instead {
        d.add_object(Stream::new(
            dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => rect(spec.media_box) },
            b"0 g 0 0 8 8 re f".to_vec(),
        ))
    } else {
        let mut image = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
        };
        for (key, value) in spec.image_extra.iter() {
            image.set(key.clone(), value.clone());
        }
        d.add_object(Stream::new(image, sample_image(spec.image_size).into_raw()))
    };
    let mut xobjects = Dictionary::new();
    xobjects.set(spec.resource_name, xobject_id);
    let resources = d.add_object(dictionary! { "XObject" => xobjects });
    let content = d.add_object(Stream::new(dictionary! {}, spec.ops.to_vec()));

    let mut page = dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content };
    if !spec.inherit_from_parent {
        page.set("MediaBox", rect(spec.media_box));
        page.set("Resources", resources);
    }
    for (key, value) in spec.page_extra.iter() {
        page.set(key.clone(), value.clone());
    }
    let page_id = d.add_object(page);
    let mut pages = dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 };
    if spec.inherit_from_parent {
        pages.set("MediaBox", rect(spec.media_box));
        pages.set("Resources", resources);
    }
    let catalog = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    d.objects.insert(pages_id, pages.into());
    d.trailer.set("Root", catalog);
    d.save(path).unwrap();
    Document::load(path).unwrap()
}

fn first_page(doc: &Document) -> ObjectId {
    doc.get_pages()[&1]
}

/// 抽取第 1 页并解码为 RGB；失败时返回错误文本供断言
fn extract(doc: &Document) -> Result<(u32, u32, RgbImage), String> {
    let (bytes, _, w, h) = extract_pdf_page_raster(doc, first_page(doc), 1).map_err(|e| e.to_string())?;
    Ok((w, h, image::load_from_memory(&bytes).unwrap().to_rgb8()))
}

fn px(img: &RgbImage, x: u32, y: u32) -> [u8; 3] {
    img.get_pixel(x, y).0
}

/// 位图与页面外观无法证明等价的页面一律拒绝，且拒绝理由必须对得上实际原因
#[test]
fn test_r6_p1_03_pdf_rejects_pages_not_equivalent_to_single_bitmap() {
    let (root, _paths, _db) = tmp_fa("r6-pdf-reject");
    let full: &[u8] = b"q 8 0 0 8 0 0 cm /Im0 Do Q";
    let mut crop = Dictionary::new();
    crop.set("CropBox", rect([0, 0, 8, 6]));
    let mut with_annot = Dictionary::new();
    with_annot.set("Annots", vec![Object::Reference(ObjectId::from((900_u32, 0_u16)))]);

    let cases: Vec<(&str, PageSpec, &str)> = vec![
        ("overscan.pdf", square_page(b"16 0 0 16 -4 -4 cm /Im0 Do"), "超出页面边界"),
        ("twice.pdf", square_page(b"q 8 0 0 8 0 0 cm /Im0 Do Q q 8 0 0 8 0 0 cm /Im0 Do Q"), "执行了 2 次图像绘制"),
        ("visible_text.pdf", square_page(b"q 8 0 0 8 0 0 cm /Im0 Do Q BT /F1 12 Tf (abc) Tj ET"), "叠加可见文字"),
        ("name.pdf", PageSpec { resource_name: "Im1", ..square_page(full) }, "未在页面 XObject 中声明"),
        ("partial.pdf", square_page(b"q 1.6 0 0 1.6 0 0 cm /Im0 Do Q"), "仅覆盖约 4%"),
        ("clip.pdf", square_page(b"q 8 0 0 8 0 0 cm 0 0 1 1 re W n /Im0 Do Q"), "剪裁路径"),
        ("skew.pdf", square_page(b"q 8 2 0 8 0 0 cm /Im0 Do Q"), "斜切"),
        ("stretch.pdf", PageSpec::new([0, 0, 16, 8], b"q 16 0 0 8 0 0 cm /Im0 Do Q", [8, 8]), "宽高比不一致"),
        ("mirror.pdf", square_page(b"q 8 0 0 -8 0 8 cm /Im0 Do Q"), "镜像翻转"),
        ("crop.pdf", PageSpec { page_extra: crop, ..square_page(full) }, "CropBox"),
        ("form.pdf", PageSpec { form_instead: true, ..square_page(full) }, "纯矢量"),
        ("annot.pdf", PageSpec { page_extra: with_annot, ..square_page(full) }, "批注或表单控件"),
    ];
    for (name, spec, needle) in &cases {
        let doc = build_pdf(&root.join(name), spec);
        let err = extract(&doc).err().unwrap_or_else(|| panic!("{name} 应被拒绝"));
        assert!(err.contains(needle), "{name}: 期望含「{needle}」，实际「{err}」");
    }
    let _ = fs::remove_dir_all(root);
}

/// 能证明等价的页面放行：继承的资源与页面框、与 MediaBox 一致的 CropBox
#[test]
fn test_r6_p1_03_pdf_accepts_inherited_resources_and_matching_crop_box() {
    let (root, _paths, _db) = tmp_fa("r6-pdf-accept");
    let square = [0, 0, 8, 8];
    let full: &[u8] = b"q 8 0 0 8 0 0 cm /Im0 Do Q";
    let (w, h, img) = extract(&build_pdf(&root.join("inherit.pdf"), &PageSpec { inherit_from_parent: true, ..PageSpec::new(square, full, [8, 8]) })).unwrap();
    assert_eq!((w, h, px(&img, 0, 0), px(&img, 7, 0)), (8, 8, RED, GREEN));

    let mut same_crop = Dictionary::new();
    same_crop.set("CropBox", rect(square));
    let doc = build_pdf(&root.join("same_crop.pdf"), &PageSpec { page_extra: same_crop, ..PageSpec::new(square, full, [8, 8]) });
    assert_eq!(extract(&doc).unwrap().0, 8);
    let _ = fs::remove_dir_all(root);
}

/// 会改变像素、抽取逻辑却不理解的图像属性一律拒绝：/Decode 翻转分量，/SMask 与 /Mask 叠加透明度，
/// 以及空的色彩空间数组
#[test]
fn test_r7_p1_o_pdf_rejects_image_attributes_that_change_pixels() {
    let (root, _paths, _db) = tmp_fa("r7-pdf-image-attrs");
    let full: &[u8] = b"q 8 0 0 8 0 0 cm /Im0 Do Q";
    let with = |key: &str, value: Object| {
        let mut extra = Dictionary::new();
        extra.set(key, value);
        extra
    };
    let cases = [
        ("decode.pdf", with("Decode", vec![1.into(), 0.into(), 1.into(), 0.into(), 1.into(), 0.into()].into()), "/Decode"),
        ("smask.pdf", with("SMask", ObjectId::from((900_u32, 0_u16)).into()), "/SMask"),
        ("mask.pdf", with("Mask", vec![255.into(), 0.into(), 0.into()].into()), "/Mask"),
        ("empty_cs.pdf", with("ColorSpace", Object::Array(vec![])), "色彩空间为空"),
    ];
    for (name, image_extra, needle) in cases {
        let doc = build_pdf(&root.join(name), &PageSpec { image_extra, ..square_page(full) });
        let err = extract(&doc).err().unwrap_or_else(|| panic!("{name} 应被拒绝"));
        assert!(err.contains(needle), "{name}: 期望含「{needle}」，实际「{err}」");
    }
    let _ = fs::remove_dir_all(root);
}

/// 内容流里的旋转绘制与 /Rotate 都要折算进抽取结果，最终像素方向与页面外观一致
#[test]
fn test_r6_p1_03_pdf_rotated_drawings_are_uprighted() {
    let (root, _paths, db) = tmp_fa("r6-pdf-rot");
    let land = [0, 0, 8, 4];
    let portrait = [0, 0, 4, 8];
    let upright: &[u8] = b"q 8 0 0 4 0 0 cm /Im0 Do Q";
    let counter_clockwise: &[u8] = b"q 0 8 -4 0 4 0 cm /Im0 Do Q";
    let mut rotate90 = Dictionary::new();
    rotate90.set("Rotate", 90);

    // 内容流逆时针 90°：原左上角红落到左下角，原右上角绿落到左上角
    let doc = build_pdf(&root.join("ccw.pdf"), &PageSpec::new(portrait, counter_clockwise, [8, 4]));
    let (w, h, img) = extract(&doc).unwrap();
    assert_eq!((w, h, px(&img, 0, 7), px(&img, 0, 0)), (4, 8, RED, GREEN));
    let book = import_pdf(&db, &root.join("ccw.pdf"), "ja".into(), "skip".into()).unwrap();
    let page = &list_pages(&db, &book.id).unwrap()[0];
    assert_eq!((page.width, page.height), (4, 8), "页面尺寸应与旋正后的位图一致");

    // 内容流 180°：左上角红落到右下角，右上角绿落到左下角
    let doc = build_pdf(&root.join("180.pdf"), &PageSpec::new(land, b"q -8 0 0 -4 8 4 cm /Im0 Do Q", [8, 4]));
    let (w, h, img) = extract(&doc).unwrap();
    assert_eq!((w, h, px(&img, 7, 3), px(&img, 0, 3)), (8, 4, RED, GREEN));

    // 仅 /Rotate 90（页面显示时顺时针转）：左上角红落到右上角
    let doc = build_pdf(&root.join("rotate.pdf"), &PageSpec { page_extra: rotate90.clone(), ..PageSpec::new(land, upright, [8, 4]) });
    let (w, h, img) = extract(&doc).unwrap();
    assert_eq!((w, h, px(&img, 3, 0), px(&img, 3, 7)), (4, 8, RED, GREEN));

    // 内容流逆时针 90° 再被 /Rotate 90 顺时针转回：外观即原始像素
    let doc = build_pdf(&root.join("both.pdf"), &PageSpec { page_extra: rotate90, ..PageSpec::new(portrait, counter_clockwise, [8, 4]) });
    let (w, h, img) = extract(&doc).unwrap();
    assert_eq!((w, h, px(&img, 0, 0), px(&img, 7, 0)), (8, 4, RED, GREEN));
    let _ = fs::remove_dir_all(root);
}

/// 写出一份 5 个对象的最小 PDF（1 catalog / 2 pages / 3 page / 4 contents），返回文件字节
fn write_minimal_pdf(path: &Path, writer: fn(File) -> AppResult<PdfStreamWriter>) -> Vec<u8> {
    let mut w = writer(File::create(path).unwrap()).unwrap();
    let (catalog, pages, page, contents) = (w.alloc_id(), w.alloc_id(), w.alloc_id(), w.alloc_id());
    w.write_stream(contents, "", b"BT 3 Tr /F1 12 Tf 7 0 0 1 20 20 Tm <0041> Tj ET").unwrap();
    w.write_obj(page, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 80] /Contents 4 0 R >>").unwrap();
    w.write_obj(pages, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>").unwrap();
    w.write_obj(catalog, "<< /Type /Catalog /Pages 2 0 R >>").unwrap();
    w.finish(catalog).unwrap();
    fs::read(path).unwrap()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// 对象偏移逼近 10 位字段上限时改用交叉引用流：行宽 11 字节（8 字节偏移），且能被标准解析器加载。
/// 未达阈值时沿用传统交叉引用表
#[test]
fn test_r6_p2_xref_stream_when_offset_field_would_overflow() {
    let dir = std::env::temp_dir().join(format!("nmv2-xref-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let (classic_path, stream_path) = (dir.join("classic.pdf"), dir.join("stream.pdf"));

    let classic = write_minimal_pdf(&classic_path, PdfStreamWriter::create);
    assert!(contains(&classic, b"\nxref\n") && contains(&classic, b"\ntrailer\n") && !contains(&classic, b"/Type /XRef"));
    assert_eq!(Document::load(&classic_path).unwrap().get_pages().len(), 1);

    let stream = write_minimal_pdf(&stream_path, PdfStreamWriter::create_forcing_xref_stream);
    assert!(contains(&stream, b"/Type /XRef") && !contains(&stream, b"\nxref\n") && !contains(&stream, b"\ntrailer\n"));
    let doc = Document::load(&stream_path).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    let xref = doc
        .objects
        .values()
        .find_map(|o| o.as_stream().ok().filter(|s| s.dict.get(b"Type").ok() == Some(&Object::Name(b"XRef".to_vec()))))
        .expect("应存在交叉引用流");
    let data = xref.decompressed_content().unwrap_or_else(|_| xref.content.clone());
    assert_eq!(xref.dict.get(b"W").unwrap(), &Object::Array(vec![1.into(), 8.into(), 2.into()]));
    let size = xref.dict.get(b"Size").unwrap().as_i64().unwrap() as usize;
    assert_eq!(data.len(), size * 11, "每条记录应为 1 + 8 + 2 字节");
    assert_eq!(data[0], 0, "对象 0 应为自由记录");
    // 每条在用记录的偏移都指向对应编号的对象头（含交叉引用流自身）
    for id in 1..size {
        let row = &data[id * 11..(id + 1) * 11];
        assert_eq!(row[0], 1, "对象 {id} 应为在用记录");
        let offset = u64::from_be_bytes(row[1..9].try_into().unwrap()) as usize;
        assert!(stream[offset..].starts_with(format!("{id} 0 obj").as_bytes()), "对象 {id} 的偏移 {offset} 未指向其对象头");
    }
    let marker = stream.windows(10).rposition(|w| w == b"startxref\n").unwrap();
    let digits: Vec<u8> = stream[marker + 10..].iter().copied().take_while(u8::is_ascii_digit).collect();
    let startxref: usize = std::str::from_utf8(&digits).unwrap().parse().unwrap();
    assert!(stream[startxref..].starts_with(b"5 0 obj"), "startxref 应指向交叉引用流自身");
    let _ = fs::remove_dir_all(&dir);
}
