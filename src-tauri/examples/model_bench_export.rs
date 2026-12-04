use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use image::RgbImage;
use new_manga_v2_lib::ai::color::analyze_region_style;
use new_manga_v2_lib::ai::engine_hub::EngineHub;
use new_manga_v2_lib::ai::registry::scan_models_dir;
use new_manga_v2_lib::ai::traits::{ImageBuffer, InpaintStrategy};
use new_manga_v2_lib::db::models_pipeline::RegionItem;
use new_manga_v2_lib::db::paths::AppPaths;
use new_manga_v2_lib::pipeline::mask_utils::{build_region_mask, crop_region_rgb, decode_rgb_image};
use serde_json::json;

/// 开发期模型对拍导出工具（绝不打入发行包）：导出每页 regions.json、clean.png 与 timing.json
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("用法: cargo run --manifest-path src-tauri/Cargo.toml --features cuda --example model_bench_export -- <输入图目录> <输出目录> [ja|ko|auto]");
        std::process::exit(2);
    }
    let in_dir = PathBuf::from(&args[1]);
    let out_dir = PathBuf::from(&args[2]);
    let lang = args.get(3).map(String::as_str).unwrap_or("ja");

    let paths = AppPaths::resolve_default()?;
    let registry = scan_models_dir(&paths.models_dir)?;
    let hub = EngineHub::new();

    for entry in fs::read_dir(&in_dir)? {
        let p = entry?.path();
        if !p.is_file() {
            continue;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("page");
        let case_dir = out_dir.join(stem);
        fs::create_dir_all(&case_dir)?;

        let raw = decode_rgb_image(&fs::read(&p)?)?;
        let t0 = Instant::now();
        let regions = hub.get_detector(&registry)?.detect(&raw, lang)?;
        let det_ms = t0.elapsed().as_millis();

        let t1 = Instant::now();
        let crops: Vec<_> = regions.iter().map(|r| crop_region_rgb(&raw, r.bbox, 6)).collect();
        let texts = if crops.is_empty() { Vec::new() } else { hub.get_ocr(&registry)?.recognize_batch(&crops, lang)? };
        let ocr_ms = t1.elapsed().as_millis();

        let json_rows: Vec<_> = regions
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let style = analyze_region_style(&raw, r.bbox, lang);
                json!({
                    "index": i,
                    "bbox": r.bbox,
                    "polygon": r.polygon,
                    "in_bubble": r.in_bubble,
                    "is_sfx": r.is_sfx,
                    "confidence": r.confidence,
                    "source_text": texts.get(i).cloned().unwrap_or_default(),
                    "text_color": style.text_color,
                    "bg_color": style.bg_color,
                })
            })
            .collect();
        fs::write(case_dir.join("regions.json"), serde_json::to_string_pretty(&json_rows)?)?;

        let t2 = Instant::now();
        let mock_items: Vec<RegionItem> = regions
            .iter()
            .enumerate()
            .map(|(i, r)| RegionItem {
                id: format!("r{i}"),
                page_id: stem.to_string(),
                sort_order: i as i64,
                panel_index: r.panel_index.map(|v| v as i64),
                bbox_x: r.bbox[0] as f64,
                bbox_y: r.bbox[1] as f64,
                bbox_w: r.bbox[2] as f64,
                bbox_h: r.bbox[3] as f64,
                polygon_json: r.polygon.as_ref().and_then(|poly| serde_json::to_string(poly).ok()),
                in_bubble: r.in_bubble,
                is_sfx: r.is_sfx,
                source_text: String::new(),
                translated_text: String::new(),
                font_family: None,
                font_size: None,
                writing_mode: "vertical".into(),
                text_color: "#000000".into(),
                stroke_color: None,
                bg_color: None,
                stroke_width: 0.0,
                rotation: 0.0,
                line_height: 1.25,
                letter_spacing: 0.0,
                text_align: "center".into(),
                style_json: "{}".into(),
                inpaint_mode: "auto".into(),
                translation_locked: false,
                inpaint_locked: false,
                region_locked: false,
                manual_edited: false,
                updated_at: String::new(),
            })
            .collect();
        let refs: Vec<&RegionItem> = mock_items.iter().filter(|r| !r.is_sfx).collect();
        let mask = build_region_mask(raw.width, raw.height, &refs, None, 5);
        let clean: ImageBuffer = hub.get_inpainter(&registry)?.inpaint(&raw, &mask)?;
        let lama_ms = t2.elapsed().as_millis();

        let _ = InpaintStrategy::Lama;
        if let Some(img) = RgbImage::from_raw(clean.width, clean.height, clean.rgb) {
            img.save(case_dir.join("clean.png"))?;
        }
        fs::write(
            case_dir.join("timing.json"),
            serde_json::to_string_pretty(&json!({
                "det_ms": det_ms,
                "ocr_ms": ocr_ms,
                "lama_ms": lama_ms,
                "total_ms": det_ms + ocr_ms + lama_ms
            }))?,
        )?;
        println!("[{stem}] regions={} det={}ms ocr={}ms lama={}ms", regions.len(), det_ms, ocr_ms, lama_ms);
    }
    hub.release_vram();
    Ok(())
}
