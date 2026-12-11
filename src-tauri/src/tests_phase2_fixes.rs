use std::fs;
use std::sync::Mutex;

use image::RgbImage;

use crate::ai::detector_post::{mask_to_polygon_sized, mask_to_rle};
use crate::ai::inpaint_lama_ffc::{irfft2_ortho_plane, rfft2_ortho_plane};
use crate::ai::ocr_rope::{pixel_unshuffle_2x2, prepare_naflex_patches, replicate_pad_features};
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::ai::translate::{parse_translation_json, TranslateBubbleInput};
use crate::db::paths::AppPaths;
use crate::db::repo_books::{insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_regions::{
    replace_unlocked_regions, update_page_branch_results, update_page_inpaint_done,
    update_region_ocr_color, DetectedRegionInsert,
};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::pipeline::mask_utils::{run_page_inpaint, PageInpaintJob};
use crate::pipeline::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};

fn tmp_root(name: &str) -> crate::tests::TempDirGuard {
    crate::tests::TempDirGuard::new(&format!("nmv2-fix-{name}"))
}

#[test]
fn test_lama_rfft_irfft_ortho_roundtrip() {
    let (h, w) = (24, 32);
    let plane: Vec<f32> = (0..h * w)
        .map(|i| ((i as f32 * 0.13).sin() + (i as f32 * 0.07).cos()) * 0.5)
        .collect();
    let spec = rfft2_ortho_plane(&plane, h, w);
    let recon = irfft2_ortho_plane(&spec, h, w);
    let max_err = plane.iter().zip(recon.iter()).map(|(a, b)| (a - b).abs()).fold(0.0_f32, f32::max);
    assert!(max_err < 1e-4, "2D RFFT/IRFFT 往返误差过大: {max_err}");
}

#[test]
fn test_rfdetr_tile_mask_mapping_and_rle() {
    let mut mask = vec![-5.0_f32; 288 * 288];
    for y in 72..144 {
        for x in 100..150 {
            mask[y * 288 + x] = 5.0;
        }
    }
    let local_bbox = [0.30, 0.25, 0.25, 0.25];
    let poly = mask_to_polygon_sized(&mask, 288, 288, &local_bbox, 0.50, 0.25).expect("应输出整页映射后的多边形");
    assert!(poly.iter().all(|pt| pt[1] >= 0.55 && pt[1] <= 0.65), "多边形未正确映射回长图整页 y 区间: {poly:?}");
    let rle = mask_to_rle(&mask, &local_bbox, 0.50, 0.25).expect("应产出有效 mask_rle");
    assert!(!rle.is_empty());
}

#[test]
fn test_hayai_odd_grid_replicate_pad_unshuffle() {
    let img = RgbImage::from_pixel(48, 80, image::Rgb([128, 64, 32]));
    let prep = prepare_naflex_patches(&img);
    assert_eq!(prep.grid_rows, 5);
    assert_eq!(prep.grid_cols, 3);
    let feats = vec![1.0_f32; prep.grid_rows * prep.grid_cols * 768];
    let (padded, pr, pc) = replicate_pad_features(&feats, prep.grid_rows, prep.grid_cols);
    assert_eq!((pr, pc), (6, 4));
    let unshuffled = pixel_unshuffle_2x2(&padded, pr, pc);
    assert_eq!(unshuffled.len(), (6 / 2) * (4 / 2) * 3072);
}

#[test]
fn test_dedup_locks_and_preserve_translate_status_on_reinpaint() {
    let root = tmp_root("dedup");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b1".into(), title: "T".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p1".into(), page_index: 0, rel_path: "1.png".into(), width: 800, height: 1200, is_webtoon_strip: false }],
    }).unwrap();

    let first = replace_unlocked_regions(&db, "p1".into(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: Some(0), bbox_x: 0.2, bbox_y: 0.2, bbox_w: 0.2, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let rid = first[0].id.clone();
    update_region_ocr_color(&db, rid.clone(), "锁定原文".into(), "#111111".into(), None, None, 20.0, "vertical".into()).unwrap();
    db.write({
        let rid = rid.clone();
        move |c| { c.execute("UPDATE regions SET region_locked = 1 WHERE id = ?1", rusqlite::params![rid])?; Ok(()) }
    }).unwrap();

    // OCR 回写不得覆盖已锁定框
    update_region_ocr_color(&db, rid.clone(), "企图覆写".into(), "#ff0000".into(), None, None, 10.0, "horizontal".into()).unwrap();
    // 重检时与锁定框 IoU >= 0.5 的候选不得重复插入
    let after = replace_unlocked_regions(&db, "p1".into(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: Some(0), bbox_x: 0.21, bbox_y: 0.20, bbox_w: 0.20, bbox_h: 0.20, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: Some(0), bbox_x: 0.65, bbox_y: 0.65, bbox_w: 0.15, bbox_h: 0.15, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();
    assert_eq!(after.len(), 2);
    assert_eq!(after.iter().find(|r| r.id == rid).unwrap().source_text, "锁定原文");

    // 翻译失败状态下执行单框重擦，必须保留 translate_status='failed' 与原错误提示
    update_page_branch_results(&db, "p1".into(), "failed".into(), "failed".into(), None, Some("LLM timeout".into())).unwrap();
    update_page_inpaint_done(&db, "p1".into(), "cache/clean/b1/p1.png".into()).unwrap();
    let p = list_pages(&db, "b1").unwrap().pop().unwrap();
    assert_eq!(p.translate_status, "failed");
    assert_eq!(p.inpaint_status, "done");
    assert_eq!(p.status, "failed");
    assert_eq!(p.error_stage.as_deref(), Some("translate"));
    assert_eq!(p.error_message.as_deref(), Some("LLM timeout"));

}

struct MockCropCheckInpainter(Mutex<Vec<(u32, u32)>>);
impl InpaintEngine for MockCropCheckInpainter {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        self.0.lock().unwrap().push((rgb.width, rgb.height));
        let mut out = rgb.rgb.clone();
        for (i, &mv) in mask.data.iter().enumerate() {
            if mv > 127 { out[i * 3] = 200; out[i * 3 + 1] = 200; out[i * 3 + 2] = 200; }
        }
        Ok(ImageBuffer { width: rgb.width, height: rgb.height, rgb: out })
    }
}

#[test]
fn test_local_crop_inpaint_preserves_locked_pixels_and_utf8_preview() {
    let root = tmp_root("crop");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    // 擦除落盘前会校验页确实存在（N2）：补一条与下面 job 对应的真实页记录
    insert_imported_book(&db, NewBookInput {
        id: "b2".into(), title: "crop".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p2".into(), page_index: 0, rel_path: "1.png".into(), width: 800, height: 800, is_webtoon_strip: false }],
    }).unwrap();
    let raw = ImageBuffer { width: 800, height: 800, rgb: vec![250u8; 800 * 800 * 3] };

    // 已有擦除底图，且左上角有人工精修锁定框像素 (10,20,30)
    let clean_dir = paths.clean_cache_dir.join("b2");
    fs::create_dir_all(&clean_dir).unwrap();
    let mut existing = RgbImage::from_pixel(800, 800, image::Rgb([255, 255, 255]));
    for y in 40..120 { for x in 40..120 { existing.put_pixel(x, y, image::Rgb([10, 20, 30])); } }
    existing.save(clean_dir.join("p2.png")).unwrap();

    let regions = replace_unlocked_regions(&db, "p2".into(), vec![]).unwrap();
    let _ = regions;
    let fake_regions = vec![
        crate::db::models_pipeline::RegionItem {
            id: "locked".into(), page_id: "p2".into(), sort_order: 0, panel_index: None,
            bbox_x: 0.05, bbox_y: 0.05, bbox_w: 0.10, bbox_h: 0.10, polygon_json: None,
            in_bubble: true, is_sfx: false, source_text: String::new(), translated_text: String::new(),
            font_family: None, font_size: None, writing_mode: "vertical".into(),
            text_color: "#000000".into(), stroke_color: None, bg_color: None,
            stroke_width: 0.0, rotation: 0.0, line_height: 1.25, letter_spacing: 0.0, text_align: "center".into(),
            style_json: "{}".into(), inpaint_mode: "auto".into(),
            translation_locked: false, inpaint_locked: true, region_locked: false, manual_edited: false, updated_at: String::new(),
        },
        crate::db::models_pipeline::RegionItem {
            id: "target".into(), page_id: "p2".into(), sort_order: 1, panel_index: None,
            bbox_x: 0.12, bbox_y: 0.12, bbox_w: 0.10, bbox_h: 0.10, polygon_json: None,
            in_bubble: true, is_sfx: false, source_text: String::new(), translated_text: String::new(),
            font_family: None, font_size: None, writing_mode: "vertical".into(),
            text_color: "#000000".into(), stroke_color: None, bg_color: None,
            stroke_width: 0.0, rotation: 0.0, line_height: 1.25, letter_spacing: 0.0, text_align: "center".into(),
            style_json: "{}".into(), inpaint_mode: "auto".into(),
            translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false, updated_at: String::new(),
        },
    ];
    let mock = std::sync::Arc::new(MockCropCheckInpainter(Mutex::new(Vec::new())));
    let mock_cl = mock.clone();
    let job = PageInpaintJob {
        book_id: "b2",
        page_id: "p2",
        existing_clean_rel: Some("cache/clean/b2/p2.png"),
        raw_rgb: &raw,
        regions: &fake_regions,
        rle_map: None,
        sfx_skip: false,
        strategy: InpaintStrategy::Lama,
        mask_dilate_offset: 0,
    };
    run_page_inpaint(&db, &job, || Ok(mock_cl)).unwrap();
    let dims = mock.0.lock().unwrap();
    assert!(dims[0].0 < 400 && dims[0].1 < 400, "局部重擦应仅裁剪局部区域推理，实际尺寸: {:?}", dims[0]);
    let saved = image::open(clean_dir.join("p2.png")).unwrap().to_rgb8();
    assert_eq!(saved.get_pixel(50, 50).0, [10, 20, 30], "已锁定像素绝不能被邻近膨胀覆盖");

    assert!(render_numbered_boxes(&raw, &[VlmBoxLabel { index: 0, bbox: [0.1, 0.1, 0.2, 0.2] }]).is_some());
    let long_cjk = "测试中文溢出".repeat(60);
    let err = parse_translation_json(&long_cjk, &[TranslateBubbleInput { id: "1".into(), index: 0, source_text: "x".into() }]).unwrap_err();
    assert!(err.to_string().contains("解析翻译 JSON 失败"));

}

#[test]
fn test_hayai_v27_naflex_and_resize_parity() {
    use crate::ai::inpaint_tiling::axis_windows;
    use crate::ai::ocr_hayai_v27::naflex_target_size;
    use crate::ai::resize_util::resize_rgb_bilinear_aa_f32;
    use image::RgbImage;

    let (th, tw, nh, nw) = naflex_target_size(55, 60, 384, 16, 64, 4.0);
    assert_eq!((th % 16, tw % 16), (0, 0));
    assert!((64..=384).contains(&(nh * nw)), "patch 数超出范围: {}", nh * nw);

    let (lth, ltw, lnh, lnw) = naflex_target_size(600, 120, 384, 16, 64, 4.0);
    assert!(lth > ltw && lnh * lnw <= 384 && lnh * lnw >= 64);

    let flat = RgbImage::from_raw(12, 8, vec![128_u8; 12 * 8 * 3]).unwrap();
    let aa = resize_rgb_bilinear_aa_f32(&flat, 4, 4);
    assert_eq!(aa.len(), 4 * 4 * 3);
    assert!((aa[0] - 128.0 / 255.0).abs() < 1e-5);

    let wins = axis_windows(crate::ai::inpaint_tiling::TILE_SIZE * 3 + 123);
    assert!(wins.len() >= 3 && wins[0].0 == 0 && wins.last().unwrap().1 == crate::ai::inpaint_tiling::TILE_SIZE * 3 + 123);
    for pair in wins.windows(2) {
        assert!(pair[0].1 > pair[1].0, "相邻切片必须有重叠防接缝");
    }
}

#[test]
fn test_rtdetr_plugin_manifest_mapping() {
    use crate::ai::detector_rtdetr::RtDetrDetector;
    use crate::ai::registry::{scan_models_dir, ModelFileManifest, ModelPluginInfo};

    let dummy = ModelPluginInfo {
        id: "missing-rtdetr".into(),
        name: "Missing".into(),
        task: "detector".into(),
        backend: "ort".into(),
        arch: "rtdetr_v2".into(),
        languages: vec!["ja".into()],
        dir_path: "nonexistent_rtdetr_dir".into(),
        weights_ready: false,
        sha256_verified: None,
        total_bytes: 0,
        files: Vec::new(),
        input: None,
        defaults: None,
        has_secret: None,
        error: Some("missing".into()),
    };
    assert!(RtDetrDetector::load_from_plugin(&dummy).is_err());

    // 严格隔离在临时目录验证 rtdetr-v2 清单解析，绝不触碰真实 %APPDATA%
    let root = tmp_root("rtdetr-manifest");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let rt_dir = paths.models_dir.join("detector").join("rtdetr-v2");
    fs::create_dir_all(&rt_dir).unwrap();
    fs::write(rt_dir.join("detector.onnx"), b"stub").unwrap();
    let mf = serde_json::json!({
        "id": "rtdetr-v2", "name": "RT-DETR", "task": "detector",
        "backend": "ort", "arch": "rtdetr_v2", "languages": ["ja"],
        "files": [{"role": "weights", "path": "detector.onnx"}]
    });
    fs::write(rt_dir.join("model.json"), mf.to_string()).unwrap();
    let reg = scan_models_dir(&paths.models_dir).unwrap();
    let found = reg.iter().find(|m| m.id == "rtdetr-v2").unwrap();
    assert!(found.weights_ready && found.arch == "rtdetr_v2");
    let _ = ModelFileManifest { role: "weights".into(), path: "detector.onnx".into(), sha256: None };
}

#[test]
fn test_audit_fixes_tiling_feather_and_detector_routing() {
    use crate::ai::detector_post::compute_vertical_tiles;
    use crate::ai::engine_hub::select_ready_plugin;
    use crate::ai::inpaint_tiling::{axis_feather_weight, OVERLAP, TILE_SIZE};
    use crate::ai::registry::ModelPluginInfo;
    use crate::ai::resize_util::resize_rgb_bilinear_aa_u8;
    use image::RgbImage;

    let v_tiles = compute_vertical_tiles(3321, 1152, 128);
    assert!(v_tiles.len() >= 3 && v_tiles[0].0 == 0);
    assert_eq!(v_tiles.last().map(|t| t.0 + t.1), Some(3321));

    let img = RgbImage::from_raw(10, 10, vec![128_u8; 300]).unwrap();
    let u8_out = resize_rgb_bilinear_aa_u8(&img, 6, 6);
    assert_eq!(u8_out.get_pixel(3, 3).0, [128, 128, 128]);

    let total = TILE_SIZE * 2;
    let s2 = TILE_SIZE - OVERLAP;
    assert!((axis_feather_weight(0, 0, TILE_SIZE, total) - 1.0).abs() < 1e-5);
    assert!(axis_feather_weight(s2, s2, s2 + TILE_SIZE, total) < axis_feather_weight(s2 + OVERLAP / 2, s2, s2 + TILE_SIZE, total));

    let mk = |id: &str, arch: &str| ModelPluginInfo {
        id: id.into(), name: id.into(), task: "detector".into(), backend: "ort".into(),
        arch: arch.into(), languages: vec!["ja".into()], dir_path: "x".into(),
        weights_ready: true, sha256_verified: None, total_bytes: 1, files: Vec::new(), input: None, defaults: None, has_secret: None, error: None,
    };
    let rank = |m: &ModelPluginInfo| match m.arch.as_str() {
        "rfdetr_seg" => Some(0),
        _ => None,
    };
    let both = vec![mk("rtdetr-v2", "rtdetr_v2"), mk("rfdetr-seg-2xl", "rfdetr_seg")];
    assert_eq!(select_ready_plugin(&both, "detector", None, "d", rank).unwrap().id, "rfdetr-seg-2xl");
    assert_eq!(select_ready_plugin(&both, "detector", Some("rtdetr-v2"), "d", rank).unwrap().id, "rtdetr-v2");
    assert!(select_ready_plugin(&[both[0].clone()], "detector", None, "d", rank).is_err());
    assert_eq!(select_ready_plugin(&[both[0].clone()], "detector", Some("rtdetr-v2"), "d", rank).unwrap().id, "rtdetr-v2");
}
