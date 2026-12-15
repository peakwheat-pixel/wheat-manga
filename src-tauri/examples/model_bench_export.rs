use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::{GrayImage, RgbImage};
use wheat_translator_lib::ai::color::analyze_region_style;
use wheat_translator_lib::ai::detector_rfdetr::build_input_tensor;
use wheat_translator_lib::ai::engine_hub::EngineHub;
use wheat_translator_lib::ai::registry::{scan_models_dir, ModelPluginInfo};
use wheat_translator_lib::ai::traits::{DetectedRegion, ImageBuffer, MaskBuffer};
use wheat_translator_lib::db::models_pipeline::RegionItem;
use wheat_translator_lib::db::paths::AppPaths;
use wheat_translator_lib::pipeline::mask_utils::{build_region_mask, crop_region_rgb, decode_rgb_image};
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
    // 导出检测输入张量只对两类本地检测器有意义：主力 RF-DETR（1152、ImageNet 归一化）与备选 RT-DETR（640、不归一化）
    let main_info = pick_detector(&registry, det_pref.as_deref())
        .filter(|m| matches!(m.arch.as_str(), "rfdetr_seg" | "rtdetr_v2"));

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
            // 长图会被切片推理，两侧切片边界不保证逐像素对应，只导出整页作为一张输入的页
            if let Some(info) = main_info {
                if !is_tiled_page(info, raw.height, raw.width) {
                    let size = input_size(info);
                    let img = RgbImage::from_raw(raw.width, raw.height, raw.rgb.clone()).ok_or("图像缓冲区尺寸不匹配")?;
                    let (tensor, filename) = input_tensor(info, &img, size);
                    let data = tensor.as_slice().ok_or("输入张量不是行优先的连续布局")?;
                    write_preprocess_npy(&case_dir, data, size, filename)?;
                }
            }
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

/// 与 EngineHub 的选择规则一致：显式指定 id 时用该插件，否则主力 `rfdetr_seg` 优先、同为主力时 id 较大者优先
fn pick_detector<'a>(registry: &'a [ModelPluginInfo], pref: Option<&str>) -> Option<&'a ModelPluginInfo> {
    let ready = |m: &&ModelPluginInfo| m.task == "detector" && m.weights_ready;
    match pref.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => registry.iter().filter(ready).find(|m| m.id == pid),
        None => registry.iter().filter(ready).max_by_key(|m| (m.arch == "rfdetr_seg", m.id.as_str())),
    }
}

/// 与检测器加载时相同的缺省值与钳制范围，保证导出的尺寸就是推理实际用的尺寸
fn input_size(info: &ModelPluginInfo) -> u32 {
    match info.arch.as_str() {
        "rtdetr_v2" => wheat_translator_lib::ai::detector_rtdetr::resolve_input_size(info.input.as_ref()),
        _ => info.input.as_ref().and_then(|v| v.get("size")).and_then(|v| v.as_u64()).unwrap_or(1152).clamp(256, 2048) as u32,
    }
}

/// 该检测器推理时构建输入张量所用的同一个函数产出的张量，以及它的 .npy 文件名
/// （文件名与 `tools/model-bench/detector_preprocess.py` 的 `PREPROCESS_FILES` 一一对应）
fn input_tensor(info: &ModelPluginInfo, img: &RgbImage, size: u32) -> (ndarray::Array4<f32>, &'static str) {
    match info.arch.as_str() {
        "rtdetr_v2" => (wheat_translator_lib::ai::detector_rtdetr::build_input_tensor(img, size), "preprocess_rtdetr.npy"),
        _ => (build_input_tensor(img, size), "preprocess_detector.npy"),
    }
}

/// 与两个检测器的 `detect` 相同的长图判定：高宽比超过 model.json 的 `dynamic_tiling_ratio`（缺省 4.0）
fn is_tiled_page(info: &ModelPluginInfo, height: u32, width: u32) -> bool {
    let ratio = info.input.as_ref().and_then(|v| v.get("dynamic_tiling_ratio")).and_then(|v| v.as_f64()).unwrap_or(4.0) as f32;
    height as f32 / width.max(1) as f32 > ratio.clamp(1.5, 20.0)
}

/// 把整页送进检测模型的输入张量写成 .npy：数据按张量的行优先顺序写出，与头里声明的 `(1, 3, size, size)` 一致，
/// 供 `bench.py` 与参考侧导出的张量逐元素比较
fn write_preprocess_npy(case_dir: &Path, data: &[f32], size: u32, filename: &str) -> Result<(), Box<dyn std::error::Error>> {
    if data.len() != (size * size * 3) as usize {
        return Err(format!("输入张量长度 {} 与 {size}×{size}×3 不符", data.len()).into());
    }
    // npy 1.0：魔数与版本、u16 小端的字典头长度、字典头（补空格到 64 字节对齐、换行结尾），后接小端 f32 数据
    let mut header = format!("{{'descr': '<f4', 'fortran_order': False, 'shape': (1, 3, {size}, {size}), }}").into_bytes();
    while (header.len() + 12) % 64 != 0 {
        header.push(b' ');
    }
    header.push(b'\n');
    let mut bytes = b"\x93NUMPY\x01\x00".to_vec();
    bytes.extend_from_slice(&(header.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&header);
    bytes.extend(data.iter().flat_map(|v| v.to_le_bytes()));
    fs::write(case_dir.join(filename), bytes)?;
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
