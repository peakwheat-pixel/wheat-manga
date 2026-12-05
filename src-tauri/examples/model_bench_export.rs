use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::{GrayImage, RgbImage};
use new_manga_v2_lib::ai::color::analyze_region_style;
use new_manga_v2_lib::ai::engine_hub::EngineHub;
use new_manga_v2_lib::ai::registry::scan_models_dir;
use new_manga_v2_lib::ai::traits::{DetectedRegion, ImageBuffer, MaskBuffer};
use new_manga_v2_lib::db::models_pipeline::RegionItem;
use new_manga_v2_lib::db::paths::AppPaths;
use new_manga_v2_lib::pipeline::mask_utils::{build_region_mask, crop_region_rgb, decode_rgb_image};
use serde_json::json;
use sha2::{Digest, Sha256};

fn is_image_file(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp"))
}

struct StagedPage {
    stem: String,
    lang: String,
    source_sha256: String,
    raw: ImageBuffer,
    regions: Vec<DetectedRegion>,
    mask: MaskBuffer,
    det_ms: u128,
    ocr_ms: u128,
}

/// 开发期模型对拍导出工具（绝不打入发行包）：分阶段互斥导出 regions.json、mask.png、clean.png 与 timing.json
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    let mut pos = Vec::new();
    let (mut det_pref, mut ocr_pref, mut detect_only) = (None::<String>, None::<String>, false);
    let mut idx = 1;
    while idx < args.len() {
        match args[idx].as_str() {
            "--detector" if idx + 1 < args.len() => { det_pref = Some(args[idx + 1].clone()); idx += 2; }
            "--ocr" if idx + 1 < args.len() => { ocr_pref = Some(args[idx + 1].clone()); idx += 2; }
            "--detect-only" => { detect_only = true; idx += 1; }
            val => { pos.push(val.to_string()); idx += 1; }
        }
    }
    if pos.len() < 2 {
        eprintln!("用法: cargo run --release --manifest-path src-tauri/Cargo.toml --features cuda --example model_bench_export -- [--detector ID] [--ocr ID] [--detect-only] <输入目录> <输出目录> [ja|ko|auto]");
        std::process::exit(2);
    }
    let (in_dir, out_dir) = (PathBuf::from(&pos[0]), PathBuf::from(&pos[1]));
    let default_lang = pos.get(2).map(String::as_str).unwrap_or("ja");

    let paths = AppPaths::resolve_default()?;
    let registry = scan_models_dir(&paths.models_dir)?;
    let hub = EngineHub::new();

    let mut files: Vec<PathBuf> = fs::read_dir(&in_dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| is_image_file(p))
        .collect();
    files.sort();

    // 阶段 A：批量检测
    let mut pages = Vec::with_capacity(files.len());
    {
        let detector = hub.get_detector_with_pref(&registry, det_pref.as_deref())?;
        for p in &files {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("page").to_string();
            let lang = if stem.starts_with("kr_") { "ko" } else { default_lang }.to_string();
            let bytes = fs::read(p)?;
            let source_sha256 = format!("{:x}", Sha256::digest(&bytes));
            let raw = decode_rgb_image(&bytes)?;
            let case_dir = out_dir.join(&stem);
            fs::create_dir_all(&case_dir)?;
            fs::write(case_dir.join("timing.json"), br#"{"complete":false}"#)?;
            let t0 = Instant::now();
            let regions = detector.detect(&raw, &lang)?;
            let det_ms = t0.elapsed().as_millis();
            let mask = build_mask_for_page(&stem, &raw, &regions);
            pages.push(StagedPage { stem, lang, source_sha256, raw, regions, mask, det_ms, ocr_ms: 0 });
        }
    }
    hub.release_detector();

    if detect_only {
        for page in pages {
            let case_dir = out_dir.join(&page.stem);
            fs::create_dir_all(&case_dir)?;
            write_regions_json(&case_dir, &page.raw, &page.regions, &page.lang, &[])?;
            fs::write(case_dir.join("timing.json"), serde_json::to_string_pretty(&json!({
                "complete": false, "det_ms": page.det_ms, "total_ms": page.det_ms
            }))?)?;
            println!("[det-only:{}] regions={} det={}ms", page.stem, page.regions.len(), page.det_ms);
        }
        hub.release_vram();
        return Ok(());
    }

    // 阶段 B：批量 OCR 并落盘 regions.json 与 mask.png（EngineHub 自动互斥释放前序池）
    {
        let ocr = hub.get_ocr_with_pref(&registry, ocr_pref.as_deref())?;
        for page in &mut pages {
            let case_dir = out_dir.join(&page.stem);
            fs::create_dir_all(&case_dir)?;
            let t1 = Instant::now();
            let crops: Vec<_> = page.regions.iter().map(|r| crop_region_rgb(&page.raw, r.bbox, 6)).collect();
            let texts = if crops.is_empty() { Vec::new() } else { ocr.recognize_batch_checked(&crops, &page.lang)?
                .into_iter().collect::<Result<Vec<_>, _>>()? };
            page.ocr_ms = t1.elapsed().as_millis();
            write_regions_json(&case_dir, &page.raw, &page.regions, &page.lang, &texts)?;
            if let Some(mimg) = GrayImage::from_raw(page.mask.width, page.mask.height, page.mask.data.clone()) {
                mimg.save(case_dir.join("mask.png"))?;
            }
        }
    }
    hub.release_vram();

    // 阶段 C：独占显存运行 Candle LaMa 擦除并落盘 clean.png 与 timing.json
    let inpainter = hub.get_inpainter(&registry)?;
    for page in pages {
        let case_dir = out_dir.join(&page.stem);
        let t2 = Instant::now();
        let clean = inpainter.inpaint(&page.raw, &page.mask)?;
        let lama_ms = t2.elapsed().as_millis();
        RgbImage::from_raw(clean.width, clean.height, clean.rgb)
            .ok_or("擦除输出尺寸不匹配")?.save(case_dir.join("clean.png"))?;
        let mask_sha = Sha256::digest(fs::read(case_dir.join("mask.png"))?);
        fs::write(case_dir.join("timing.json"), serde_json::to_string_pretty(&json!({
            "complete": true, "source_sha256": page.source_sha256, "mask_sha256": format!("{mask_sha:x}"),
            "det_ms": page.det_ms, "ocr_ms": page.ocr_ms, "lama_ms": lama_ms,
            "total_ms": page.det_ms + page.ocr_ms + lama_ms
        }))?)?;
        println!("[{}] regions={} det={}ms ocr={}ms lama={}ms", page.stem, page.regions.len(), page.det_ms, page.ocr_ms, lama_ms);
    }
    hub.release_vram();
    Ok(())
}

fn write_regions_json(case_dir: &Path, raw: &ImageBuffer, regions: &[DetectedRegion], lang: &str, texts: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let rows: Vec<_> = regions.iter().enumerate().map(|(i, r)| {
        let style = analyze_region_style(raw, r.bbox, lang);
        json!({
            "index": i, "bbox": r.bbox, "polygon": r.polygon,
            "in_bubble": r.in_bubble, "is_sfx": r.is_sfx, "confidence": r.confidence,
            "source_text": texts.get(i).cloned().unwrap_or_default(),
            "text_color": style.text_color, "bg_color": style.bg_color,
        })
    }).collect();
    fs::write(case_dir.join("regions.json"), serde_json::to_string_pretty(&rows)?)?;
    Ok(())
}

fn build_mask_for_page(stem: &str, raw: &ImageBuffer, regions: &[DetectedRegion]) -> MaskBuffer {
    let items: Vec<RegionItem> = regions.iter().enumerate().map(|(i, r)| RegionItem {
        id: format!("r{i}"), page_id: stem.to_string(), sort_order: i as i64,
        panel_index: r.panel_index.map(|v| v as i64),
        bbox_x: r.bbox[0] as f64, bbox_y: r.bbox[1] as f64, bbox_w: r.bbox[2] as f64, bbox_h: r.bbox[3] as f64,
        polygon_json: r.polygon.as_ref().and_then(|poly| serde_json::to_string(poly).ok()),
        in_bubble: r.in_bubble, is_sfx: r.is_sfx, source_text: String::new(), translated_text: String::new(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), style_json: "{}".into(), inpaint_mode: "auto".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false,
        updated_at: String::new(),
    }).collect();
    let refs: Vec<&RegionItem> = items.iter().filter(|r| !r.is_sfx).collect();
    let rles = regions.iter().enumerate().filter_map(|(i, r)|
        r.mask_rle.clone().map(|mask| (format!("r{i}"), mask))).collect();
    build_region_mask(raw.width, raw.height, &refs, Some(&rles), 5)
}
