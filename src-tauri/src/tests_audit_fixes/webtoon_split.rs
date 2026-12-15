//! 条漫留白智能切图与安全导入回归测试

use std::fs;
use std::path::Path;

use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

use crate::db::repo_books::list_pages;
use crate::media::importer::import_folder_with_title;
use crate::media::reader::read_page_raw;
use crate::media::webtoon_seam::{find_preferred_seam, CutTier, WebtoonSplitOptions};
use crate::media::webtoon_split::{split_webtoon_to_dir, WebtoonSplitSource};
use crate::tests_final_audit::tmp_fa;

fn fill_band(img: &mut RgbImage, y0: u32, y1: u32, color: [u8; 3]) {
    let w = img.width();
    for y in y0..y1.min(img.height()) {
        for x in 0..w {
            img.put_pixel(x, y, Rgb(color));
        }
    }
}

fn fill_text_noise(img: &mut RgbImage, y0: u32, y1: u32) {
    let w = img.width();
    for y in y0..y1.min(img.height()) {
        for x in 0..w {
            let v = if ((x / 3 + y * 5) % 2) == 0 { 10 } else { 245 };
            img.put_pixel(x, y, Rgb([v, v.wrapping_sub(20), 255 - v]));
        }
    }
}

fn save_png(img: &RgbImage, path: &Path) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    img.save_with_format(path, ImageFormat::Png).unwrap();
}

#[test]
fn solid_white_and_black_bands_hit_midpoint() {
    let mut white_img = RgbImage::new(200, 1600);
    fill_text_noise(&mut white_img, 0, 1600);
    fill_band(&mut white_img, 1080, 1140, [255, 255, 255]);
    let opts = WebtoonSplitOptions {
        min_height: 600,
        target_height: 1120,
        max_height: 1400,
        hard_max_height: 2000,
        ..Default::default()
    };
    let cut = find_preferred_seam(white_img.as_raw(), 200, 1600, &opts, false).unwrap();
    assert_eq!(cut.tier, CutTier::SolidBand);
    assert!((1105..=1115).contains(&cut.y), "white cut.y={}", cut.y);

    let mut black_img = RgbImage::new(200, 1600);
    fill_text_noise(&mut black_img, 0, 1600);
    fill_band(&mut black_img, 960, 1000, [8, 8, 8]);
    let cut_b = find_preferred_seam(black_img.as_raw(), 200, 1600, &opts, false).unwrap();
    assert_eq!(cut_b.tier, CutTier::SolidBand);
    assert!((975..=985).contains(&cut_b.y), "black cut.y={}", cut_b.y);
}

#[test]
fn gradient_hits_low_grad_and_full_texture_hits_min_energy() {
    // 1) 无纯色带：存在横向平滑天空渐变（行内 std≈17 > 3.5，相邻梯度 ≈ 0.4 <= 14.0）+ 高频文字带
    let mut grad_img = RgbImage::new(200, 1500);
    fill_text_noise(&mut grad_img, 0, 1500);
    for y in 950..1100 {
        let base = 40_u8.saturating_add(((y - 950) / 3) as u8);
        for x in 0..200 {
            let v = base.saturating_add((x * 60 / 200) as u8);
            grad_img.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    let opts = WebtoonSplitOptions {
        min_height: 600,
        target_height: 1050,
        max_height: 1200,
        hard_max_height: 1450,
        ..Default::default()
    };
    let cut_g = find_preferred_seam(grad_img.as_raw(), 200, 1500, &opts, true).unwrap();
    assert_eq!(cut_g.tier, CutTier::LowGradient);
    assert!((950..1100).contains(&cut_g.y), "low_grad y={}", cut_g.y);

    // 2) 全屏高频纹理，但某狭窄带对比度略低 -> 退化到 MinEnergy 且挑低能量区
    let mut noisy = RgbImage::new(200, 1500);
    fill_text_noise(&mut noisy, 0, 1500);
    for y in 1010..1035 {
        for x in 0..200 {
            let v = if ((x + y) % 2) == 0 { 100 } else { 150 };
            noisy.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    let cut_m = find_preferred_seam(noisy.as_raw(), 200, 1500, &opts, true).unwrap();
    assert_eq!(cut_m.tier, CutTier::MinEnergy);
    assert!((1005..=1040).contains(&cut_m.y), "min_energy y={}", cut_m.y);

    // 3) 若低梯度带出现在 max_height(1200) 之外的 1300..1400，二/三级兜底也绝不越过 max_height
    let mut beyond_img = RgbImage::new(200, 1500);
    fill_text_noise(&mut beyond_img, 0, 1500);
    for y in 1300..1400 {
        for x in 0..200 {
            let v = 60_u8.saturating_add((x * 60 / 200) as u8);
            beyond_img.put_pixel(x, y, Rgb([v, v, v]));
        }
    }
    let cut_clamped = find_preferred_seam(beyond_img.as_raw(), 200, 1500, &opts, true).unwrap();
    assert_ne!(cut_clamped.tier, CutTier::SolidBand);
    assert!(cut_clamped.y <= opts.max_height, "clamped y={} > max={}", cut_clamped.y, opts.max_height);
}

#[test]
fn merge_first_repairs_split_bubble_and_preserves_chapters_and_originals() {
    let (root, _paths, db) = tmp_fa("webtoon_merge");
    let src_dir = root.join("韩漫测试");
    let out_dir = root.join("韩漫测试_smart_split");

    // ch01: 宽 100 的封面 + 2 张宽 120 的碎图（气泡跨在图1底部 800..900 与图2顶部 0..100，随后 y=420..480 为纯白留白）
    let mut cover = RgbImage::new(100, 700);
    fill_band(&mut cover, 0, 700, [180, 120, 90]);
    save_png(&cover, &src_dir.join("ch01").join("001.png"));

    let mut p1 = RgbImage::new(120, 900);
    fill_text_noise(&mut p1, 0, 900);
    save_png(&p1, &src_dir.join("ch01").join("002.png"));

    let mut p2 = RgbImage::new(120, 900);
    fill_text_noise(&mut p2, 0, 900);
    fill_band(&mut p2, 420, 480, [255, 255, 255]); // 拼接后位于 y = 1320..1380（中线 1350）
    save_png(&p2, &src_dir.join("ch01").join("003.png"));

    // ch02: 常规短图，验证保留分章子目录
    let mut ch2_img = RgbImage::new(120, 650);
    fill_band(&mut ch2_img, 0, 650, [240, 240, 240]);
    save_png(&ch2_img, &src_dir.join("ch02").join("001.png"));

    let orig_p2_bytes = fs::read(src_dir.join("ch01").join("003.png")).unwrap();
    let opts = WebtoonSplitOptions {
        merge_first: true,
        min_height: 600,
        target_height: 1200,
        max_height: 1450,
        hard_max_height: 2000,
        output_format: "png".into(),
    };
    let (report, created) = split_webtoon_to_dir(
        &db,
        &WebtoonSplitSource::Folder(src_dir.clone()),
        &out_dir,
        &opts,
    )
    .unwrap();
    assert!(created);
    assert_eq!(report.chapter_dirs, 2);
    assert_eq!(report.input_image_count, 4);
    assert_eq!(report.solid_seam_cuts, 1);
    assert_eq!(report.passthrough_count, 2); // cover + ch02 短图直接无损直通

    // 原图字节丝毫未变
    assert_eq!(fs::read(src_dir.join("ch01").join("003.png")).unwrap(), orig_p2_bytes);

    // 校验 ch01 输出：封面(700) + 第一段(约1350，完整保留跨界气泡) + 第二段(450)
    let ch1_out = out_dir.join("ch01");
    let h1 = imagesize::size(ch1_out.join("0001.png")).unwrap().height;
    let h2 = imagesize::size(ch1_out.join("0002.png")).unwrap().height;
    let h3 = imagesize::size(ch1_out.join("0003.png")).unwrap().height;
    assert_eq!(h1, 700);
    assert!((1345..=1355).contains(&h2), "merged first cut h2={h2}");
    assert_eq!(h2 + h3, 1800);

    // 导入书架保留原文件夹书名且全部页面可读
    let orig_name = src_dir.file_name().unwrap().to_string_lossy().to_string();
    let book = import_folder_with_title(&db, &out_dir, "ko".into(), "skip".into(), Some(orig_name.clone())).unwrap();
    assert_eq!(book.title, orig_name);
    assert_eq!(book.chapter_count, 2);
    let pages = list_pages(&db, &book.id).unwrap();
    assert_eq!(pages.len(), report.output_image_count);
    for page in &pages {
        assert!(!read_page_raw(&db, &page.id).unwrap().bytes.is_empty());
    }
}

#[test]
fn output_dir_safety_validation_rejects_unsafe_targets() {
    let (root, paths, db) = tmp_fa("webtoon_safety");
    let src_dir = root.join("src");
    let mut img = RgbImage::new(100, 100);
    fill_band(&mut img, 0, 100, [255, 255, 255]);
    save_png(&img, &src_dir.join("01.png"));
    let opts = WebtoonSplitOptions::default();

    // 1) 同目录
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(src_dir.clone()), &src_dir, &opts).is_err());
    // 2) 输出在源目录内部
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(src_dir.clone()), &src_dir.join("sub"), &opts).is_err());
    // 3) 输出包含源目录
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(src_dir.clone()), &root, &opts).is_err());
    // 4) 输出为非空已有目录
    let non_empty = root.join("non_empty");
    fs::create_dir_all(&non_empty).unwrap();
    fs::write(non_empty.join("keep.txt"), b"keep").unwrap();
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(src_dir.clone()), &non_empty, &opts).is_err());
    assert_eq!(fs::read(non_empty.join("keep.txt")).unwrap(), b"keep");
    // 5) 输出在应用 cache 目录内
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(src_dir), &paths.clean_cache_dir.join("split"), &opts).is_err());
}

#[test]
fn images_mode_jpeg_and_rgba_white_bg_and_empty_source_does_not_create_dir() {
    let (root, _paths, db) = tmp_fa("webtoon_images");
    let empty_dir = root.join("empty_src");
    fs::create_dir_all(&empty_dir).unwrap();
    let empty_out = root.join("should_not_exist");
    assert!(split_webtoon_to_dir(&db, &WebtoonSplitSource::Folder(empty_dir), &empty_out, &WebtoonSplitOptions::default()).is_err());
    assert!(!empty_out.exists(), "源目录为空时不应提前创建输出目录");

    // 1) Images 模式：2 张同宽 JPEG 拼接并在留白处写出 valid JPEG (q=95)
    let mut j1 = RgbImage::new(120, 900);
    fill_text_noise(&mut j1, 0, 900);
    let mut j2 = RgbImage::new(120, 900);
    fill_text_noise(&mut j2, 0, 900);
    fill_band(&mut j2, 420, 480, [255, 255, 255]);
    let j1_path = root.join("01.jpg");
    let j2_path = root.join("02.jpeg");
    j1.save_with_format(&j1_path, ImageFormat::Jpeg).unwrap();
    j2.save_with_format(&j2_path, ImageFormat::Jpeg).unwrap();

    let jpg_out = root.join("jpg_out");
    let jpg_opts = WebtoonSplitOptions {
        merge_first: true,
        min_height: 600,
        target_height: 1200,
        max_height: 1450,
        hard_max_height: 2000,
        output_format: "auto".into(),
    };
    let (jpg_rep, _) = split_webtoon_to_dir(&db, &WebtoonSplitSource::Images(vec![j1_path, j2_path]), &jpg_out, &jpg_opts).unwrap();
    assert_eq!(jpg_rep.solid_seam_cuts, 1);
    assert_eq!(jpg_rep.output_image_count, 2);
    assert!(jpg_out.join("0001.jpg").is_file());
    assert_eq!(image::open(jpg_out.join("0001.jpg")).unwrap().width(), 120);

    // 2) RGBA 透明图切图后透明区域按白底合成而非变黑
    let mut rgba = RgbaImage::from_pixel(120, 1600, Rgba([0, 0, 0, 0]));
    for y in 0..950 {
        for x in 0..120 {
            let v = if ((x + y) % 2) == 0 { 20 } else { 220 };
            rgba.put_pixel(x, y, Rgba([v, v, v, 255]));
        }
    }
    let rgba_path = root.join("alpha_tall.png");
    rgba.save_with_format(&rgba_path, ImageFormat::Png).unwrap();
    let rgba_out = root.join("rgba_out");
    let png_opts = WebtoonSplitOptions { merge_first: false, output_format: "png".into(), ..jpg_opts };
    let (rgba_rep, _) = split_webtoon_to_dir(&db, &WebtoonSplitSource::Images(vec![rgba_path]), &rgba_out, &png_opts).unwrap();
    assert!(rgba_rep.output_image_count >= 2);
    let slice_rgb = image::open(rgba_out.join("0002.png")).unwrap().to_rgb8();
    assert_eq!(slice_rgb.get_pixel(10, 10).0, [255, 255, 255]);
}
