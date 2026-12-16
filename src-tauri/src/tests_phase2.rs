use std::sync::Arc;
use std::time::Instant;

use crate::ai::color::analyze_region_style;
use crate::ai::detector_post::{nms_candidates, RawCandidate};
use crate::ai::detector_rfdetr::best_containing_bubble;
use crate::ai::engine_hub::EngineHub;
use crate::ai::ocr_rope::{build_mrope_pair, build_prefill_mask, pixel_unshuffle_2x2};
use crate::ai::registry::scan_models_dir;
use crate::ai::traits::{ImageBuffer, MaskBuffer};
use crate::db::models_pipeline::SaveGlossaryInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_glossary::{delete_glossary_term, list_glossary_terms, upsert_glossary_term};
use crate::db::repo_regions::{
    list_page_regions, replace_unlocked_regions, update_page_branch_results,
    update_region_translation, DetectedRegionInsert,
};
use crate::db::DbManager;

fn temp_dir(name: &str) -> crate::tests::TempDirGuard {
    crate::tests::TempDirGuard::new(&format!("nmv2-p2-{name}"))
}

#[test]
fn test_detector_post_in_bubble_and_nms() {
    let bubbles = vec![RawCandidate {
        class_id: 2,
        confidence: 0.9,
        bbox: [0.1, 0.1, 0.4, 0.4],
        local_bbox: [0.1, 0.1, 0.4, 0.4],
        tile_y_offset: 0.0,
        tile_y_scale: 1.0,
        mask_288: None,
    }];
    // 生产路径的 in_bubble 判定（RfDetrDetector::detect 使用的 best_containing_bubble）：text 框面积 >= 80% 落入 bubble
    let inside = best_containing_bubble(&[0.12, 0.12, 0.3, 0.3], &bubbles, 0.80);
    assert_eq!(inside.map(|(idx, _)| idx), Some(0));
    assert!(best_containing_bubble(&[0.45, 0.45, 0.4, 0.4], &bubbles, 0.80).is_none());

    let dup = vec![
        RawCandidate { class_id: 0, confidence: 0.9, bbox: [0.1, 0.1, 0.2, 0.2], local_bbox: [0.1, 0.1, 0.2, 0.2], tile_y_offset: 0.0, tile_y_scale: 1.0, mask_288: None },
        RawCandidate { class_id: 0, confidence: 0.7, bbox: [0.11, 0.11, 0.2, 0.2], local_bbox: [0.11, 0.11, 0.2, 0.2], tile_y_offset: 0.0, tile_y_scale: 1.0, mask_288: None },
        RawCandidate { class_id: 0, confidence: 0.8, bbox: [0.6, 0.6, 0.2, 0.2], local_bbox: [0.6, 0.6, 0.2, 0.2], tile_y_offset: 0.0, tile_y_scale: 1.0, mask_288: None },
    ];
    let kept = nms_candidates(dup, 0.5);
    assert_eq!(kept.len(), 2);

    // 同文本嵌套大/小框（IoU 仅 ~0.28 < 0.5，但小框被大框覆盖 >= 80%）也应合并去重
    let nested = vec![
        RawCandidate { class_id: 0, confidence: 0.9, bbox: [0.1, 0.1, 0.2, 0.2], local_bbox: [0.1, 0.1, 0.2, 0.2], tile_y_offset: 0.0, tile_y_scale: 1.0, mask_288: None },
        RawCandidate { class_id: 0, confidence: 0.36, bbox: [0.11, 0.11, 0.1, 0.1], local_bbox: [0.11, 0.11, 0.1, 0.1], tile_y_offset: 0.0, tile_y_scale: 1.0, mask_288: None },
    ];
    assert_eq!(nms_candidates(nested, 0.5).len(), 1);
}

#[test]
fn test_color_sampling_and_rope_tables() {
    let mut rgb = vec![255u8; 64 * 64 * 3];
    for y in 20..44 {
        for x in 20..44 {
            let idx = (y * 64 + x) * 3;
            rgb[idx] = 46;
            rgb[idx + 1] = 25;
            rgb[idx + 2] = 22;
        }
    }
    let img = ImageBuffer { width: 64, height: 64, rgb };
    let sample = analyze_region_style(&img, [0.0, 0.0, 1.0, 1.0], "ja");
    assert_eq!(sample.bg_color.as_deref(), Some("#ffffff"));
    // 白底上的近黑/微暖暗灰（如 #2e1916）应吸附为纯黑，且抗锯齿边缘不得误采成假描边
    assert_eq!(sample.text_color, "#000000");
    assert_eq!(sample.stroke_color, None);
    assert!(sample.outer_ring_low_variance);

    // 真彩色字（高饱和红色）应保留真实色号
    let mut red_rgb = vec![255u8; 64 * 64 * 3];
    for y in 20..44 {
        for x in 20..44 {
            let idx = (y * 64 + x) * 3;
            red_rgb[idx] = 210;
            red_rgb[idx + 1] = 45;
            red_rgb[idx + 2] = 55;
        }
    }
    let red_sample = analyze_region_style(&ImageBuffer { width: 64, height: 64, rgb: red_rgb }, [0.0, 0.0, 1.0, 1.0], "ko");
    assert_eq!(red_sample.text_color, "#d22d37");

    // 黑底白字应保留浅色/白色字，不得误吸附为纯黑
    let mut inv_rgb = vec![16u8; 64 * 64 * 3];
    for y in 20..44 {
        for x in 20..44 {
            let idx = (y * 64 + x) * 3;
            inv_rgb[idx] = 240;
            inv_rgb[idx + 1] = 240;
            inv_rgb[idx + 2] = 240;
        }
    }
    let inv_sample = analyze_region_style(&ImageBuffer { width: 64, height: 64, rgb: inv_rgb }, [0.0, 0.0, 1.0, 1.0], "ja");
    assert_eq!(inv_sample.text_color, "#f0f0f0");

    let (c, s) = build_mrope_pair(2.0, 3.0);
    assert!((c[0] - 2.0_f32.cos()).abs() < 1e-5);
    assert!((s[16] - 3.0_f32.sin()).abs() < 1e-5);

    let mask = build_prefill_mask(4);
    assert!(mask[[0, 0, 0, 4]].is_infinite());
    assert_eq!(mask[[0, 0, 4, 0]], 0.0);

    let feats = vec![1.0_f32; 4 * 768];
    let un = pixel_unshuffle_2x2(&feats, 2, 2);
    assert_eq!(un.len(), 3072);
}

#[test]
fn test_locks_glossary_and_branch_status() {
    let root = temp_dir("locks");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths).unwrap();

    let book = insert_imported_book(
        &db,
        NewBookInput {
            id: "b-p2".into(),
            title: "P2".into(),
            source_type: "folder".into(),
            source_path: root.to_string_lossy().to_string(),
            language_hint: "ja".into(),
            sfx_policy: "skip".into(),
            pages: vec![NewPageInput {
                id: "p-p2".into(),
                page_index: 0,
                rel_path: "01.png".into(),
                width: 800,
                height: 1200,
                is_webtoon_strip: false,
            }],
        },
    )
    .unwrap();

    let regions = replace_unlocked_regions(
        &db,
        "p-p2".into(),
        vec![DetectedRegionInsert {
            sort_order: 0,
            panel_index: Some(0),
            bbox_x: 0.1,
            bbox_y: 0.1,
            bbox_w: 0.2,
            bbox_h: 0.2,
            polygon_json: None,
            in_bubble: true,
            is_sfx: false,
            writing_mode: "vertical".into(),
        }],
    )
    .unwrap();
    let rid = regions[0].id.clone();

    update_region_translation(&db, rid.clone(), "原始译文".into(), false).unwrap();
    db.write({
        let rid = rid.clone();
        move |c| {
            c.execute("UPDATE regions SET translation_locked = 1 WHERE id = ?1", rusqlite::params![rid])?;
            Ok(())
        }
    })
    .unwrap();
    // 已加译文锁后重译不得覆盖
    update_region_translation(&db, rid.clone(), "覆盖企图".into(), true).unwrap();
    let after = list_page_regions(&db, "p-p2").unwrap();
    assert_eq!(after[0].translated_text, "原始译文");

    // 仅擦除成功而翻译失败时，error_stage 为 translate
    update_page_branch_results(&db, "p-p2".into(), "failed".into(), "done".into(), Some("cache/clean/b-p2/p-p2.png".into()), Some("timeout".into())).unwrap();
    let page = list_pages(&db, &book.id).unwrap().pop().unwrap();
    assert_eq!(page.status, "failed");
    assert_eq!(page.error_stage.as_deref(), Some("translate"));

    let term = upsert_glossary_term(
        &db,
        SaveGlossaryInput {
            id: None,
            book_id: Some(book.id.clone()),
            source_term: "太郎".into(),
            target_term: "太郎".into(),
            is_do_not_translate: true,
            note: None,
        },
    )
    .unwrap();
    assert_eq!(list_glossary_terms(&db, Some(&book.id)).unwrap().len(), 1);
    delete_glossary_term(&db, term.id).unwrap();

}

/// 真机 GPU 集成测试：使用本机 %APPDATA%\NewMangaV2\models\ 真实 3 套模型在 RTX 5070 Ti 上执行一次推理。
/// 默认不运行：需要本机装有模型与 GPU 环境。手动运行：
/// `cargo test --manifest-path src-tauri/Cargo.toml --lib test_real_gpu_models_smoke -- --ignored`
#[test]
#[ignore = "需要本机真实模型与 GPU 环境，不进入常规测试；手动运行方式见函数注释"]
fn test_real_gpu_models_smoke() {
    let paths = AppPaths::resolve_default().unwrap();
    let registry = scan_models_dir(&paths.models_dir).unwrap();
    let hub = Arc::new(EngineHub::new());

    // 构造 256x256 含黑字的测试漫画块
    let mut rgb = vec![245u8; 256 * 256 * 3];
    for y in 90..150 {
        for x in 80..176 {
            if (x + y) % 5 == 0 {
                let idx = (y * 256 + x) * 3;
                rgb[idx] = 20;
                rgb[idx + 1] = 20;
                rgb[idx + 2] = 20;
            }
        }
    }
    let img = ImageBuffer { width: 256, height: 256, rgb };

    let t0 = Instant::now();
    let det_rf = hub.get_detector_with_pref(&registry, Some("rfdetr-seg-2xl")).unwrap();
    let det_res = det_rf.detect(&img, "ja").unwrap();
    assert!(!det_res.is_empty(), "主力检测器在含文字的测试图上应至少检出一个框");
    println!("REAL_RFDETR_MS={} BOXES={}", t0.elapsed().as_millis(), det_res.len());
    hub.release_detector();

    let t0_rt = Instant::now();
    let det_rt = hub.get_detector_with_pref(&registry, Some("rtdetr-v2")).unwrap();
    let rt_res = det_rt.detect(&img, "ja").unwrap();
    assert!(!rt_res.is_empty(), "备选检测器在含文字的测试图上应至少检出一个框");
    println!("REAL_RTDETR_MS={} BOXES={}", t0_rt.elapsed().as_millis(), rt_res.len());
    hub.release_detector();

    let t1 = Instant::now();
    let ocr = hub.get_ocr_with_pref(&registry, Some("hayai-v2.7-onnx")).unwrap();
    let ocr_res = ocr.recognize_batch(&[img.clone()], "ja").unwrap();
    assert_eq!(ocr_res.len(), 1, "OCR 应对每张输入图返回一条识别结果");
    println!("REAL_OCR_V27_MS={}", t1.elapsed().as_millis());

    let mut mask = vec![0u8; 256 * 256];
    for y in 100..140 {
        for x in 90..166 {
            mask[y * 256 + x] = 255;
        }
    }
    let t2 = Instant::now();
    let inp = hub.get_inpainter(&registry).unwrap();
    let cleaned = inp.inpaint(&img, &MaskBuffer { width: 256, height: 256, data: mask }).unwrap();
    assert_eq!(cleaned.rgb.len(), img.rgb.len());
    println!("REAL_LAMA_MS={}", t2.elapsed().as_millis());

    hub.release_vram();
}
