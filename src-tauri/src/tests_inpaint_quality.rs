use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

use image::{Rgb, RgbImage};

use crate::ai::detector_rle::{bundle_mask_rle, decode_rle_mask_buffer, mask_to_rle_sized, mask_to_rle_threshold, split_mask_rle};
use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::commands::settings::validate_setting_key;
use crate::db::models_workbench::{MergeRegionsInput, UpdateRegionInput};
use crate::db::paths::AppPaths;
use crate::db::repo_books::{insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_regions::{replace_unlocked_regions, DetectedRegionInsert};
use crate::db::repo_workbench::{merge_regions, set_page_locked, update_region};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::import_folder;
use crate::pipeline::brush_inpaint::inpaint_clean_brush_sync;
use crate::pipeline::brush_ops::BrushStrokePoint;
use crate::pipeline::inpaint_crop::{run_page_inpaint, run_page_inpaint_filtered, PageInpaintJob};
use crate::pipeline::mask_morph::{
    adaptive_inpaint_dilate_px, close_disk_mask, dilate_disk_mask, erode_disk_mask,
};
use crate::pipeline::mask_utils::build_inpaint_mask;

struct FillWhiteInp;
impl InpaintEngine for FillWhiteInp {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer> {
        let mut out = rgb.clone();
        for (i, &mv) in mask.data.iter().enumerate() {
            if mv > 127 {
                out.rgb[i * 3..i * 3 + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        Ok(out)
    }
}

fn mock_lama_plugin(root: &std::path::Path) -> ModelPluginInfo {
    ModelPluginInfo {
        id: "mock-lama".into(), name: "Mock LaMa".into(), task: "inpaint".into(),
        backend: "candle".into(), arch: "lama".into(), languages: vec![],
        dir_path: root.to_string_lossy().into(), weights_ready: true, sha256_verified: Some(true),
        total_bytes: 1, files: vec![], input: None, defaults: None, has_secret: None, error: None,
    }
}

#[test]
fn test_adaptive_dilate_and_disk_morph() {
    assert_eq!(adaptive_inpaint_dilate_px(1350, 1920, 0), 15);
    assert_eq!(adaptive_inpaint_dilate_px(800, 12000, 0), 9);
    assert_eq!(adaptive_inpaint_dilate_px(1350, 1920, 4), 19);
    assert_eq!(adaptive_inpaint_dilate_px(1350, 1920, -4), 11);
    assert_eq!(adaptive_inpaint_dilate_px(40, 40, 0), 3);

    // 圆形膨胀与腐蚀几何精度校验
    let mut src = vec![0u8; 21 * 21];
    src[10 * 21 + 10] = 255;
    let dil = dilate_disk_mask(&src, 21, 21, 3);
    assert_eq!(dil[10 * 21 + 13], 255); // dx=3, dy=0 -> r=3 <= 3
    assert_eq!(dil[13 * 21 + 13], 0);   // dx=3, dy=3 -> r=4.24 > 3
    let er = erode_disk_mask(&dil, 21, 21, 3);
    assert_eq!(er[10 * 21 + 10], 255);
    assert_eq!(er[10 * 21 + 11], 0);

    // 闭运算填平单像素内部孔洞
    let mut hole = vec![0u8; 15 * 15];
    for y in 4..=10 {
        for x in 4..=10 {
            hole[y * 15 + x] = 255;
        }
    }
    hole[7 * 15 + 7] = 0;
    let closed = close_disk_mask(&hole, 15, 15, 2);
    assert_eq!(closed[7 * 15 + 7], 255);

    assert!(validate_setting_key("inpaint.mask_dilate_offset").is_ok());
    assert!(validate_setting_key("detector.conf_threshold").is_ok());
}

#[test]
fn test_sfx_skip_overlap_does_not_shield_dialogue() {
    let root = crate::tests::TempDirGuard::new("nmv2-sfx-noshield");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-sfx".into(), title: "S".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p-sfx".into(), page_index: 0, rel_path: "1.png".into(), width: 100, height: 100, is_webtoon_strip: false }],
    }).unwrap();
    let regs = replace_unlocked_regions(&db, "p-sfx".into(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.30, bbox_y: 0.30, bbox_w: 0.30, bbox_h: 0.30, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: None, bbox_x: 0.10, bbox_y: 0.10, bbox_w: 0.80, bbox_h: 0.80, polygon_json: None, in_bubble: false, is_sfx: true, writing_mode: "vertical".into() },
    ]).unwrap();
    let raw = ImageBuffer { width: 100, height: 100, rgb: vec![40u8; 100 * 100 * 3] };
    let job = PageInpaintJob {
        book_id: "b-sfx", page_id: "p-sfx", existing_clean_rel: None, raw_rgb: &raw,
        regions: &regs, rle_map: None, sfx_skip: true, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    run_page_inpaint_filtered(&db, &job, None, None, || Ok(Arc::new(FillWhiteInp))).unwrap();
    let clean = image::open(db.paths().clean_cache_dir.join("b-sfx").join("p-sfx.png")).unwrap().to_rgb8();
    assert_eq!(clean.get_pixel(45, 45).0, [255, 255, 255], "SFX 大框不得屏蔽内部对白框擦除");
    assert_eq!(clean.get_pixel(12, 12).0, [40, 40, 40], "未被对白覆盖的 SFX 区域应保留原图");
}

#[test]
fn test_bubble_safe_mask_and_rle_persistence_clear_on_edit() {
    let root = crate::tests::TempDirGuard::new("nmv2-rle-persist");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    let src = root.join("m");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(500, 500, Rgb([200, 200, 200])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // 构造 288x288 logits：文字框偏下靠近气泡边，气泡局限在 [0.2..0.6, 0.2..0.6]
    let mut t_logits = vec![-3.0_f32; 288 * 288];
    let mut b_logits = vec![-3.0_f32; 288 * 288];
    for y in 58..173 {
        for x in 58..173 {
            b_logits[y * 288 + x] = 3.0;
        }
    }
    for y in 150..172 {
        for x in 90..140 {
            t_logits[y * 288 + x] = 2.0;
        }
    }
    let tr = mask_to_rle_sized(&t_logits, 288, 288, &[0.3, 0.5, 0.2, 0.1], 0.0, 1.0);
    let br = mask_to_rle_threshold(&b_logits, 288, 288, &[0.2, 0.2, 0.4, 0.4], 0.0, 1.0, 0.0);
    let bundled = bundle_mask_rle(tr, br).unwrap();
    assert!(split_mask_rle(&bundled).1.is_some());

    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.3, bbox_y: 0.5, bbox_w: 0.2, bbox_h: 0.1, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
        DetectedRegionInsert { sort_order: 1, panel_index: None, bbox_x: 0.65, bbox_y: 0.5, bbox_w: 0.2, bbox_h: 0.1, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();
    let rle_str = std::str::from_utf8(&bundled).unwrap().to_string();
    let mut map = HashMap::new();
    map.insert(regs[0].id.clone(), bundled);
    let mask = build_inpaint_mask(500, 500, &[&regs[0]], Some(&map), 0);
    // 气泡外(y=320, 约0.64>0.60)不应被 wide 膨胀穿破黑边
    assert_eq!(mask.data[320 * 500 + 200], 0);
    // 文字中心应当必擦
    assert_eq!(mask.data[280 * 500 + 200], 255);

    // 写入持久化 mask_rle，然后修改 bbox 验证自动清理，再验证 merge_regions 自动清理
    db.write({
        let (id0, id1, rs) = (regs[0].id.clone(), regs[1].id.clone(), rle_str);
        move |c| {
            let s = serde_json::json!({"mask_rle": rs}).to_string();
            c.execute("UPDATE regions SET style_json=?1 WHERE id=?2 OR id=?3", rusqlite::params![s, id0, id1])?;
            Ok(())
        }
    }).unwrap();
    let edited = update_region(&db, UpdateRegionInput {
        id: regs[0].id.clone(), bbox_x: 0.32, bbox_y: 0.5, bbox_w: 0.2, bbox_h: 0.1,
        in_bubble: true, is_sfx: false, source_text: "A".into(), translated_text: "B".into(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: true,
    }).unwrap();
    assert!(!edited.style_json.contains("mask_rle"));

    let merged = merge_regions(&db, MergeRegionsInput {
        page_id: page.id, region_ids: vec![regs[1].id.clone(), regs[0].id.clone()],
    }).unwrap();
    assert!(!merged[0].style_json.contains("mask_rle"));
}

#[test]
fn test_inpaint_clean_brush_and_locks() {
    let root = crate::tests::TempDirGuard::new("nmv2-inpaint-brush");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    let src = root.join("m");
    fs::create_dir_all(&src).unwrap();
    RgbImage::from_pixel(120, 120, Rgb([50, 60, 70])).save(src.join("01.png")).unwrap();
    let book = import_folder(&db, &src, "ja".into(), "skip".into()).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();

    // 右侧 [0.55..0.85, 0.2..0.8] 设为 inpaint_locked
    let regs = replace_unlocked_regions(&db, page.id.clone(), vec![
        DetectedRegionInsert { sort_order: 0, panel_index: None, bbox_x: 0.55, bbox_y: 0.2, bbox_w: 0.3, bbox_h: 0.6, polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into() },
    ]).unwrap();
    db.write({
        let id0 = regs[0].id.clone();
        move |c| { c.execute("UPDATE regions SET inpaint_locked=1 WHERE id=?1", [id0])?; Ok(()) }
    }).unwrap();

    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(None, None, None, None, Some("mock-lama"), Some(Arc::new(FillWhiteInp)));
    let registry = vec![mock_lama_plugin(&root)];
    let strokes = vec![BrushStrokePoint { x: 0.15, y: 0.5 }, BrushStrokePoint { x: 0.70, y: 0.5 }];

    let updated = inpaint_clean_brush_sync(&db, &hub, &registry, &page.id, &strokes, 0.08).unwrap();
    assert!(updated.clean_image_path.is_some());
    let clean = image::open(db.paths().clean_cache_dir.join(&book.id).join(format!("{}.png", page.id))).unwrap().to_rgb8();
    assert_eq!(clean.get_pixel(20, 60).0, [255, 255, 255], "未锁定涂抹区应被局部 LaMa 重绘");
    assert_eq!(clean.get_pixel(80, 60).0, [50, 60, 70], "inpaint_locked 保护区及 5px 边框不得被涂抹修改");

    set_page_locked(&db, page.id.clone(), true).unwrap();
    assert!(inpaint_clean_brush_sync(&db, &hub, &registry, &page.id, &strokes, 0.08).is_err());

    // 解锁后若仅涂抹 inpaint_locked 保护区内部，不得改写磁盘文件或 updated_at
    set_page_locked(&db, page.id.clone(), false).unwrap();
    let before_page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    let clean_file = db.paths().clean_cache_dir.join(&book.id).join(format!("{}.png", before_page.id));
    let before_bytes = fs::read(&clean_file).unwrap();
    let lock_only = vec![BrushStrokePoint { x: 0.70, y: 0.50 }];
    let after_skip = inpaint_clean_brush_sync(&db, &hub, &registry, &before_page.id, &lock_only, 0.03).unwrap();
    assert_eq!(after_skip.updated_at, before_page.updated_at, "全落保护区的涂抹不得刷新 updated_at");
    assert_eq!(fs::read(&clean_file).unwrap(), before_bytes, "全落保护区的涂抹不得覆写底图");

    // 已有底图丢失且存在 inpaint_locked 框时，涂抹重擦必须拒绝以原图覆盖
    fs::remove_file(&clean_file).unwrap();
    assert!(inpaint_clean_brush_sync(&db, &hub, &registry, &before_page.id, &strokes, 0.08).is_err());
    assert!(!clean_file.exists(), "锁区保护拒绝后不得重新生成底图");
}

#[test]
fn test_rle_bounds_guard_and_local_crop_context_uses_clean_base() {
    assert!(decode_rle_mask_buffer(b"0,0,1000000,1000000,1,0,1,288,288:1", 64, 64).is_none());
    assert!(decode_rle_mask_buffer(b"0,0,4,4,1,0,1,288,288:18446744073709551615", 64, 64).is_none());
    assert!(decode_rle_mask_buffer(b"0,0,2,2,1,NaN,1,288,288:4", 64, 64).is_none());

    let root = crate::tests::TempDirGuard::new("nmv2-crop-ctx");
    let db = DbManager::open(AppPaths::from_root(root.clone(), false).unwrap()).unwrap();
    // 擦除落盘前会校验页确实存在（N2）：补一条与下面 job 对应的真实页记录
    insert_imported_book(&db, NewBookInput {
        id: "b-ctx".into(), title: "ctx".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p-ctx".into(), page_index: 0, rel_path: "1.png".into(), width: 200, height: 200, is_webtoon_strip: false }],
    }).unwrap();
    let clean_dir = db.paths().clean_cache_dir.join("b-ctx");
    fs::create_dir_all(&clean_dir).unwrap();
    RgbImage::from_pixel(200, 200, Rgb([210, 220, 230])).save(clean_dir.join("p-ctx.png")).unwrap();
    let raw = ImageBuffer { width: 200, height: 200, rgb: vec![10u8; 200 * 200 * 3] };

    struct CaptureCtxInp(std::sync::Mutex<Option<[u8; 3]>>);
    impl InpaintEngine for CaptureCtxInp {
        fn inpaint(&self, rgb: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> {
            *self.0.lock().unwrap() = Some([rgb.rgb[0], rgb.rgb[1], rgb.rgb[2]]);
            Ok(rgb.clone())
        }
    }
    let cap = Arc::new(CaptureCtxInp(std::sync::Mutex::new(None)));
    let reg = vec![crate::db::models_pipeline::RegionItem {
        id: "r1".into(), page_id: "p-ctx".into(), sort_order: 0, panel_index: None,
        bbox_x: 0.4, bbox_y: 0.4, bbox_w: 0.2, bbox_h: 0.2, polygon_json: None,
        in_bubble: true, is_sfx: false, source_text: String::new(), translated_text: String::new(),
        font_family: None, font_size: None, writing_mode: "vertical".into(), text_color: "#000000".into(),
        stroke_color: None, bg_color: None, stroke_width: 0.0, rotation: 0.0, line_height: 1.25,
        letter_spacing: 0.0, text_align: "center".into(), style_json: "{}".into(), inpaint_mode: "lama".into(),
        translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false, updated_at: String::new(),
    }];
    let job = PageInpaintJob {
        book_id: "b-ctx", page_id: "p-ctx", existing_clean_rel: Some("cache/clean/b-ctx/p-ctx.png"),
        raw_rgb: &raw, regions: &reg, rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    let cap_cl = cap.clone();
    run_page_inpaint(&db, &job, || Ok(cap_cl)).unwrap();
    assert_eq!(*cap.0.lock().unwrap(), Some([210, 220, 230]), "局部重擦周边未锁上下文必须来自已擦底图而非原图");
}
