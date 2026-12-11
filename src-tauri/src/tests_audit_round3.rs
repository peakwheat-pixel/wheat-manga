use std::fs;
use std::sync::Arc;

use image::RgbImage;
use lopdf::{dictionary, Document};

use crate::ai::detector_post::{decode_rle_to_mask, mask_to_polygon_sized, mask_to_rle_sized};
use crate::ai::engine_hub::{select_ready_plugin, EngineHub};
use crate::ai::glossary::{filter_confirmed_glossary, sample_lines_evenly};
use crate::ai::inpaint_tiling::{im2col_buffer_bytes, IM2COL_FALLBACK_TILE};
use crate::ai::registry::{scan_models_dir, ModelPluginInfo};
use crate::ai::traits::{DetectedRegion, DetectorEngine, ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::ai::translate::{parse_translation_json, TranslateBubbleInput};
use crate::commands::settings::{validate_provider_input, validate_setting_key};
use crate::db::models::{ReadingStateItem, SaveProviderInput};
use crate::db::models_pipeline::SaveGlossaryInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{delete_book, insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_glossary::{confirm_book_auto_glossary, list_glossary_terms, upsert_glossary_term};
use crate::db::repo_reading::save_reading_state;
use crate::db::repo_regions::{replace_unlocked_regions, update_region_translation, DetectedRegionInsert};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::{import_folder, strip_verbatim_prefix};
use crate::media::reader::read_bounded_bytes;
use crate::pipeline::mask_utils::{parse_hex_rgb, run_page_inpaint, PageInpaintJob};

fn tmp_root(name: &str) -> crate::tests::TempDirGuard {
    crate::tests::TempDirGuard::new(&format!("nmv2-r3-{name}"))
}

/// 什么也检测不到的检测器
struct NoDet;
impl DetectorEngine for NoDet {
    fn detect(&self, _: &ImageBuffer, _: &str) -> AppResult<Vec<DetectedRegion>> { Ok(vec![]) }
}

#[test]
fn test_r3_im2col_budget_unc_and_hex_non_ascii() {
    assert!(im2col_buffer_bytes(IM2COL_FALLBACK_TILE) <= 2 * 1024 * 1024 * 1024);
    assert_eq!(strip_verbatim_prefix(r"\\?\UNC\srv\share\a"), r"\\srv\share\a");
    assert_eq!(strip_verbatim_prefix(r"\\?\C:\manga\01.png"), r"C:\manga\01.png");
    // 精确 6 字节非 ASCII 字符串（修复前 &h[0..2] 会在 UTF-8 字符边界处 panic）
    assert_eq!(parse_hex_rgb("#中文"), [255, 255, 255]);
    assert_eq!(parse_hex_rgb("#1a2b3c"), [0x1a, 0x2b, 0x3c]);
}

#[test]
fn test_r3_manual_edited_and_corrupt_or_missing_clean_guard() {
    let root = tmp_root("clean");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-r3".into(), title: "R3".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![
            NewPageInput { id: "p-r3".into(), page_index: 0, rel_path: "1.png".into(), width: 64, height: 64, is_webtoon_strip: false },
            // 擦除落盘前会校验页确实存在：这一页只用于「原子保存无残留」那一步
            NewPageInput { id: "p-r3-ok".into(), page_index: 1, rel_path: "2.png".into(), width: 64, height: 64, is_webtoon_strip: false },
        ],
    }).unwrap();

    let regs = replace_unlocked_regions(&db, "p-r3".into(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    let rid = regs[0].id.clone();
    update_region_translation(&db, rid.clone(), "人工修订译文".into(), false).unwrap();
    db.write({
        let rid = rid.clone();
        move |c| { c.execute("UPDATE regions SET manual_edited = 1 WHERE id = ?1", rusqlite::params![rid])?; Ok(()) }
    }).unwrap();
    update_region_translation(&db, rid.clone(), "批翻覆盖".into(), false).unwrap();
    assert_eq!(crate::db::repo_regions::get_region(&db, &rid).unwrap().unwrap().translated_text, "人工修订译文");
    update_region_translation(&db, rid.clone(), "显式单框重译".into(), true).unwrap();
    assert_eq!(crate::db::repo_regions::get_region(&db, &rid).unwrap().unwrap().translated_text, "显式单框重译");

    struct DummyInp;
    impl InpaintEngine for DummyInp {
        fn inpaint(&self, r: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(r.clone()) }
    }
    let raw = ImageBuffer { width: 64, height: 64, rgb: vec![240u8; 64 * 64 * 3] };
    let mut locked_r = regs[0].clone();
    locked_r.inpaint_locked = true;

    // 1. clean 文件缺失且存在 inpaint_locked 框时，拒绝以原图为基底覆盖
    let job_missing = PageInpaintJob {
        book_id: "b-r3", page_id: "p-r3", existing_clean_rel: None,
        raw_rgb: &raw, regions: &[locked_r.clone()], rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    assert!(run_page_inpaint(&db, &job_missing, || Ok(Arc::new(DummyInp))).is_err());

    // 2. clean 文件损坏且存在 inpaint_locked 框时，拒绝覆盖并保持原损坏文件不被改写
    let clean_dir = paths.clean_cache_dir.join("b-r3");
    fs::create_dir_all(&clean_dir).unwrap();
    let clean_file = clean_dir.join("p-r3.png");
    fs::write(&clean_file, b"TRUNCATED_BROKEN_PNG").unwrap();
    let job_corrupt = PageInpaintJob {
        book_id: "b-r3", page_id: "p-r3", existing_clean_rel: Some("cache/clean/b-r3/p-r3.png"),
        raw_rgb: &raw, regions: &[locked_r], rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    assert!(run_page_inpaint(&db, &job_corrupt, || Ok(Arc::new(DummyInp))).is_err());
    assert_eq!(fs::read(&clean_file).unwrap(), b"TRUNCATED_BROKEN_PNG");

    // 3. 原子保存无 .tmp.png 残留
    let mut unlocked_r = regs[0].clone();
    unlocked_r.inpaint_locked = false;
    let job_ok = PageInpaintJob {
        book_id: "b-r3", page_id: "p-r3-ok", existing_clean_rel: None,
        raw_rgb: &raw, regions: &[unlocked_r], rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama, mask_dilate_offset: 0,
    };
    run_page_inpaint(&db, &job_ok, || Ok(Arc::new(DummyInp))).unwrap();
    assert!(!fs::read_dir(&clean_dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".tmp.")));
}

#[test]
fn test_r3_backup_rollback_and_busy_cache_preserves_old_generation() {
    let root = tmp_root("bk-rb");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-rb".into(), title: "RB".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(), pages: vec![],
    }).unwrap();

    // 直接进入已校验后的切换阶段，注入真实新库启动失败。外层校验会提前拒绝触发器。
    let stage = root.join("stage");
    fs::create_dir_all(stage.join("cache/clean")).unwrap();
    fs::write(paths.clean_cache_dir.join("old.png"), b"old").unwrap();
    fs::write(stage.join("cache/clean/new.png"), b"new").unwrap();
    let poison = rusqlite::Connection::open(stage.join("library.sqlite")).unwrap();
    crate::db::schema::init_schema_and_seeds(&poison).unwrap();
    poison.execute_batch("CREATE TRIGGER block BEFORE INSERT ON prompt_templates BEGIN SELECT RAISE(ABORT,'seed failure'); END;").unwrap();
    drop(poison);
    let err = db.replace_staged(&stage,crate::db::restore_swap::Trust::Local);
    assert!(err.as_ref().unwrap_err().to_string().contains("seed failure"));
    assert_eq!(fs::read(paths.clean_cache_dir.join("old.png")).unwrap(), b"old");
    assert!(!paths.clean_cache_dir.join("new.png").exists());
    assert!(err.is_err());
    assert_eq!(crate::db::repo_books::list_books(&db).unwrap()[0].id, "b-rb");

    let cached_book = paths.clean_cache_dir.join("b-rb");
    fs::create_dir_all(&cached_book).unwrap();
    let held_path = cached_book.join("p1.png");
    fs::write(&held_path, b"img").unwrap();
    let snap = crate::db::backup::create_backup(&db, true, "snap").unwrap();
    #[cfg(windows)]
    let _holder = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&held_path).unwrap()
    };
    #[cfg(not(windows))]
    let _holder = {
        let mut p = fs::metadata(&cached_book).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&cached_book, p).unwrap();
    };
    let res = crate::db::backup::restore_backup(&db, &snap.filename);
    #[cfg(windows)]
    assert!(res.is_err(), "旧缓存独占时必须中止整次恢复");
    #[cfg(not(windows))]
    assert!(res.unwrap().cache_restored);
    assert_eq!(crate::db::repo_books::list_books(&db).unwrap()[0].id, "b-rb");
    drop(_holder);
}

#[test]
fn test_r3_hub_poison_zip_limit_glossary_case_pdf_and_mask320() {
    // 1. 真实 EngineHub 中毒后仍可正常恢复：释放之后检测器槽照常可用，能重新装进检测器并取出来用
    let hub = EngineHub::new();
    let registry = vec![ModelPluginInfo {
        id: "mock-det".into(), name: "mock-det".into(), task: "detector".into(), backend: "ort".into(), arch: "rfdetr_seg".into(),
        languages: vec![], dir_path: ".".into(), weights_ready: true, sha256_verified: None, total_bytes: 1, files: vec![],
        input: None, defaults: None, has_secret: None, error: None,
    }];
    hub.poison_detector_for_test();
    hub.release_detector();
    hub.seed_mock_engines(Some("mock-det"), Some(Arc::new(NoDet)), None, None, None, None);
    let det = hub.get_detector_with_pref(&registry, Some("mock-det")).expect("中毒并释放之后仍应能重新加载检测器");
    assert!(det.detect(&ImageBuffer { width: 2, height: 2, rgb: vec![0; 12] }, "ja").unwrap().is_empty());

    // 2. read_bounded_bytes 真实拒绝超限载荷（不信任 ZIP 声明尺寸）
    let oversize = vec![0xABu8; 64];
    assert!(read_bounded_bytes(std::io::Cursor::new(&oversize), 32).is_err());
    assert_eq!(read_bounded_bytes(std::io::Cursor::new(&oversize), 64).unwrap().len(), 64);

    let root = tmp_root("misc");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let empty_dir = paths.models_dir.join("detector").join("empty-m");
    fs::create_dir_all(&empty_dir).unwrap();
    fs::write(empty_dir.join("model.json"), r#"{"id":"empty-m","name":"E","task":"detector","backend":"ort","arch":"rfdetr_seg","files":[]}"#).unwrap();
    let reg = scan_models_dir(&paths.models_dir).unwrap();
    assert!(!reg[0].weights_ready);
    assert!(select_ready_plugin(&reg, "detector", Some("empty-m"), "检测", |_| Some(0)).is_err());

    // 3. 术语大小写区分（Auto: 不被误认为 auto:）、均匀采样与宽容 JSON
    let db = DbManager::open(paths).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-g".into(), title: "G".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(), pages: vec![],
    }).unwrap();
    upsert_glossary_term(&db, SaveGlossaryInput {
        id: None, book_id: Some("b-g".into()), source_term: "佐藤".into(), target_term: "佐藤".into(),
        is_do_not_translate: true, note: Some("auto: 人名".into()),
    }).unwrap();
    upsert_glossary_term(&db, SaveGlossaryInput {
        id: None, book_id: Some("b-g".into()), source_term: "铃木".into(), target_term: "铃木".into(),
        is_do_not_translate: true, note: Some("Auto: 手工备注".into()),
    }).unwrap();
    let raw_g = list_glossary_terms(&db, Some("b-g")).unwrap();
    assert_eq!(filter_confirmed_glossary(&raw_g).len(), 1);
    assert_eq!(confirm_book_auto_glossary(&db, "b-g".into()).unwrap(), 1);
    let after_g = list_glossary_terms(&db, Some("b-g")).unwrap();
    assert_eq!(after_g.iter().find(|t| t.source_term == "铃木").unwrap().note.as_deref(), Some("Auto: 手工备注"));
    assert_eq!(sample_lines_evenly(&[vec!["a".into(); 200], vec!["b".into(); 200]], 100).len(), 100);
    let parsed = parse_translation_json(r#"{"0": 123, "1": "好"}"#, &[
        TranslateBubbleInput { id: "r0".into(), index: 0, source_text: "s0".into() },
        TranslateBubbleInput { id: "r1".into(), index: 1, source_text: "s1".into() },
    ]).unwrap();
    assert_eq!(parsed["r0"], "123");

    // 4. 设置白名单、provider_id、book_id、reading_state、PDF Rotate=90、320x320 掩膜与循环文件夹导入
    assert!(validate_setting_key("evil.key").is_err());
    assert!(validate_provider_input(&SaveProviderInput {
        provider_id: "bad id!".into(), name: "n".into(), base_url: "ftp://x".into(), model: "m".into(), vlm_enabled: false, disable_thinking: false, api_key: None, launch_command: None,
    }).is_err());
    assert!(delete_book(&db, "../escape".into()).is_err());
    assert!(save_reading_state(&db, ReadingStateItem {
        book_id: "b-g".into(), current_page_index: 0, scroll_offset_y: 0.0,
        read_direction: "invalid".into(), layout_mode: "single".into(), bookmarks_json: "[]".into(), updated_at: String::new(),
    }).is_err());

    let mut doc = Document::with_version("1.5");
    let pid = doc.add_object(dictionary! { "Type" => "Page", "MediaBox" => vec![0.into(), 0.into(), 800.into(), 1200.into()], "Rotate" => 90 });
    assert_eq!(crate::media::importer_pdf::pdf_page_dimensions(&doc, pid), Some((1200, 800)));

    let mut m320 = vec![-1.0_f32; 320 * 320];
    for y in 80..160 { for x in 80..160 { m320[y * 320 + x] = 3.0; } }
    assert!(mask_to_polygon_sized(&m320, 320, 320, &[0.2, 0.2, 0.4, 0.4], 0.0, 1.0).is_some());
    let rle320 = mask_to_rle_sized(&m320, 320, 320, &[0.2, 0.2, 0.4, 0.4], 0.0, 1.0).unwrap();
    let mut dst = vec![0u8; 100 * 100];
    assert!(decode_rle_to_mask(&rle320, 100, 100, 1, &mut dst));

    let img_dir = root.join("imgs");
    fs::create_dir_all(&img_dir).unwrap();
    RgbImage::from_pixel(32, 32, image::Rgb([10, 20, 30])).save(img_dir.join("01.png")).unwrap();
    let b = import_folder(&db, &img_dir, "ja".into(), "skip".into()).unwrap();
    assert_eq!(list_pages(&db, &b.id).unwrap().len(), 1);
}
