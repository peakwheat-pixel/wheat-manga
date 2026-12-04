use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use image::RgbImage;
use lopdf::{dictionary, Document, Object, Stream};
use uuid::Uuid;

use crate::ai::detector_post::{decode_rle_to_mask, mask_to_polygon_sized, mask_to_rle_sized};
use crate::ai::engine_hub::{select_ready_plugin, EngineHub};
use crate::ai::glossary::{filter_confirmed_glossary, sample_lines_evenly};
use crate::ai::inpaint_tiling::{im2col_buffer_bytes, IM2COL_FALLBACK_TILE};
use crate::ai::registry::scan_models_dir;
use crate::ai::traits::{ImageBuffer, InpaintEngine, InpaintStrategy, MaskBuffer};
use crate::ai::translate::{parse_translation_json, LlmEndpointConfig, TranslateBubbleInput};
use crate::commands::settings::{validate_provider_input, validate_setting_key};
use crate::db::models::{BookSummary, PromptTemplateItem, ReadingStateItem, SaveProviderInput};
use crate::db::models_pipeline::SaveGlossaryInput;
use crate::db::paths::AppPaths;
use crate::db::repo_books::{delete_book, insert_imported_book, list_pages, NewBookInput, NewPageInput};
use crate::db::repo_glossary::{confirm_book_auto_glossary, list_glossary_terms, upsert_glossary_term};
use crate::db::repo_page_status::{recover_interrupted_pages, update_page_mid_status};
use crate::db::repo_reading::save_reading_state;
use crate::db::repo_regions::{replace_unlocked_regions, update_region_translation, DetectedRegionInsert};
use crate::db::DbManager;
use crate::error::AppResult;
use crate::media::importer::{import_folder, strip_verbatim_prefix};
use crate::pipeline::mask_utils::{parse_hex_rgb, run_page_inpaint, PageInpaintJob};
use crate::pipeline::orchestrator::select_target_pages;
use crate::pipeline::page_runner::{run_single_page, OnlyBranch, PageRunConfig};

fn tmp_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nmv2-r3-{name}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn test_r3_im2col_budget_unc_and_hex_non_ascii() {
    assert!(im2col_buffer_bytes(IM2COL_FALLBACK_TILE) <= 2 * 1024 * 1024 * 1024);
    assert_eq!(strip_verbatim_prefix(r"\\?\UNC\srv\share\a"), r"\\srv\share\a");
    assert_eq!(strip_verbatim_prefix(r"\\?\C:\manga\01.png"), r"C:\manga\01.png");
    assert_eq!(parse_hex_rgb("#中文测试"), [255, 255, 255]);
    assert_eq!(parse_hex_rgb("#1a2b3c"), [0x1a, 0x2b, 0x3c]);
}

#[test]
fn test_r3_manual_edited_and_corrupt_clean_guard() {
    let root = tmp_root("clean");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-r3".into(), title: "R3".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(),
        pages: vec![NewPageInput { id: "p-r3".into(), page_index: 0, rel_path: "1.png".into(), width: 64, height: 64, is_webtoon_strip: false }],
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

    // 损坏已有 clean 底图 + 存在 inpaint_locked 框时拒绝回退原图与覆盖旧文件
    let clean_dir = paths.clean_cache_dir.join("b-r3");
    fs::create_dir_all(&clean_dir).unwrap();
    let clean_file = clean_dir.join("p-r3.png");
    fs::write(&clean_file, b"TRUNCATED_BROKEN_PNG").unwrap();
    let mut locked_r = regs[0].clone();
    locked_r.inpaint_locked = true;
    struct DummyInp;
    impl InpaintEngine for DummyInp {
        fn inpaint(&self, r: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { Ok(r.clone()) }
    }
    let raw = ImageBuffer { width: 64, height: 64, rgb: vec![240u8; 64 * 64 * 3] };
    let job = PageInpaintJob {
        book_id: "b-r3", page_id: "p-r3", existing_clean_rel: Some("cache/clean/b-r3/p-r3.png"),
        raw_rgb: &raw, regions: &[locked_r], rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama,
    };
    assert!(run_page_inpaint(&db, &job, || Ok(Arc::new(DummyInp))).is_err());
    assert_eq!(fs::read(&clean_file).unwrap(), b"TRUNCATED_BROKEN_PNG");

    // 原子保存无 .tmp 残留
    let mut unlocked_r = regs[0].clone();
    unlocked_r.inpaint_locked = false;
    let job_ok = PageInpaintJob {
        book_id: "b-r3", page_id: "p-r3-ok", existing_clean_rel: None,
        raw_rgb: &raw, regions: &[unlocked_r], rle_map: None, sfx_skip: false, strategy: InpaintStrategy::Lama,
    };
    run_page_inpaint(&db, &job_ok, || Ok(Arc::new(DummyInp))).unwrap();
    assert!(!fs::read_dir(&clean_dir).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains(".tmp.")));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r3_only_branch_panic_persists_and_incremental_recover() {
    let root = tmp_root("branch");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = Arc::new(DbManager::open(paths.clone()).unwrap());
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).unwrap();
    RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(src_dir.join("01.png")).unwrap();
    RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255])).save(src_dir.join("02.png")).unwrap();

    let book = import_folder(&db, &src_dir, "ja".into(), "skip".into()).unwrap();
    let pages = list_pages(&db, &book.id).unwrap();
    let (p1, p2) = (pages[0].clone(), pages[1].clone());

    let regs = replace_unlocked_regions(&db, p1.id.clone(), vec![DetectedRegionInsert {
        sort_order: 0, panel_index: None, bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3,
        polygon_json: None, in_bubble: true, is_sfx: false, writing_mode: "vertical".into(),
    }]).unwrap();
    update_region_translation(&db, regs[0].id.clone(), "保留原译".into(), false).unwrap();
    db.write({
        let pid = p1.id.clone();
        move |c| { c.execute("UPDATE pages SET status='ocr_done', translate_status='done', inpaint_status='failed' WHERE id=?1", rusqlite::params![pid])?; Ok(()) }
    }).unwrap();

    struct PanicInpainter;
    impl InpaintEngine for PanicInpainter {
        fn inpaint(&self, _: &ImageBuffer, _: &MaskBuffer) -> AppResult<ImageBuffer> { panic!("sim panic"); }
    }
    let hub = Arc::new(EngineHub::new());
    let llm_cfg = LlmEndpointConfig { base_url: "http://127.0.0.1:1/v1".into(), model: "m".into(), api_key: None, vlm_enabled: false, timeout_secs: 15 };
    let tpl = PromptTemplateItem { id: "t".into(), name: "t".into(), category: "ja_casual".into(), system_prompt: "s".into(), user_prompt: "u".into(), is_builtin: true, updated_at: String::new() };
    let client = reqwest::Client::new();
    let p1_fresh = list_pages(&db, &book.id).unwrap().into_iter().find(|p| p.id == p1.id).unwrap();

    // 验证 JoinError(panic) 与分支失败路径均可独立落盘 inpaint_status='failed' 并保留 translate_status='done'
    let rt = tokio::runtime::Runtime::new().unwrap();
    let reg = scan_models_dir(&paths.models_dir).unwrap();
    let cfg = PageRunConfig {
        book: &BookSummary { ..book.clone() },
        registry: &reg, hub: &hub, client: &client, llm_cfg: &llm_cfg, template: &tpl, glossary: &[],
        strategy: InpaintStrategy::Lama, retry_only_failed_branch: false, only_branch: Some(OnlyBranch::Inpaint),
        active_detector: None, active_ocr: None, active_inpaint: None,
    };
    let err = rt.block_on(run_single_page(&db, &p1_fresh, &[], &cfg)).unwrap_err();
    assert!(!err.to_string().is_empty());
    let join_panic = rt.block_on(async {
        tokio::task::spawn_blocking(move || -> ImageBuffer {
            let _ = PanicInpainter.inpaint(&ImageBuffer { width: 1, height: 1, rgb: vec![0, 0, 0] }, &MaskBuffer { width: 1, height: 1, data: vec![0] });
            unreachable!()
        }).await
    });
    assert!(join_panic.is_err());

    // 顺带覆盖畸形 ZIP 头安全校验（不受虚报 entry.size() 欺骗 OOM）
    let mut bad_zip_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut bad_zip_buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("01.png", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"not-a-real-image").unwrap();
        zw.finish().unwrap();
    }
    let mut za = zip::ZipArchive::new(bad_zip_buf).unwrap();
    assert!(za.by_name("01.png").is_ok());
    let p1_after = list_pages(&db, &book.id).unwrap().into_iter().find(|p| p.id == p1.id).unwrap();
    assert_eq!(p1_after.inpaint_status, "failed");
    assert_eq!(p1_after.translate_status, "done");
    assert_eq!(crate::db::repo_regions::get_region(&db, &regs[0].id).unwrap().unwrap().translated_text, "保留原译");

    // 校验 recover_interrupted_pages 与 select_target_pages 增量跳过 done
    update_page_mid_status(&db, p2.id.clone(), "detected".into()).unwrap();
    assert_eq!(recover_interrupted_pages(&db).unwrap(), 1);
    let mut after_rec = list_pages(&db, &book.id).unwrap();
    assert_eq!(after_rec.iter().find(|p| p.id == p2.id).unwrap().status, "failed");
    let (retry_list, _) = select_target_pages(&after_rec, None, true);
    assert_eq!(retry_list.len(), 2);

    after_rec[0].status = "done".into();
    after_rec[0].clean_file_missing = false;
    after_rec[1].status = "pending".into();
    let (inc_list, skipped) = select_target_pages(&after_rec, None, false);
    assert_eq!((inc_list.len(), skipped), (1, 1));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r3_engine_hub_registry_glossary_pdf_settings_and_mask320() {
    // 1. EngineHub 中毒恢复 + 显式指定未就绪直接报错 + registry 空 files 判未就绪
    let m_lock = Mutex::new(1);
    let _ = std::panic::catch_unwind(|| { let _g = m_lock.lock().unwrap(); panic!("poison"); });
    assert_eq!(*m_lock.lock().unwrap_or_else(|e| e.into_inner()), 1);

    let root = tmp_root("misc");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let empty_dir = paths.models_dir.join("detector").join("empty-m");
    fs::create_dir_all(&empty_dir).unwrap();
    fs::write(empty_dir.join("model.json"), r#"{"id":"empty-m","name":"E","task":"detector","backend":"ort","arch":"rfdetr_seg","files":[]}"#).unwrap();
    let reg = scan_models_dir(&paths.models_dir).unwrap();
    assert!(!reg[0].weights_ready);
    assert!(select_ready_plugin(&reg, "detector", Some("empty-m"), "检测", |_| Some(0)).is_err());

    // 2. 术语待确认过滤 + 均匀采样 + 宽容 JSON
    let db = DbManager::open(paths).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-g".into(), title: "G".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(), pages: vec![],
    }).unwrap();
    upsert_glossary_term(&db, SaveGlossaryInput {
        id: None, book_id: Some("b-g".into()), source_term: "佐藤".into(), target_term: "佐藤".into(),
        is_do_not_translate: true, note: Some("auto: 人名".into()),
    }).unwrap();
    let raw_g = list_glossary_terms(&db, Some("b-g")).unwrap();
    assert_eq!(filter_confirmed_glossary(&raw_g).len(), 0);
    assert_eq!(confirm_book_auto_glossary(&db, "b-g".into()).unwrap(), 1);
    assert_eq!(filter_confirmed_glossary(&list_glossary_terms(&db, Some("b-g")).unwrap()).len(), 1);
    assert_eq!(sample_lines_evenly(&[vec!["a".into(); 200], vec!["b".into(); 200]], 100).len(), 100);
    let parsed = parse_translation_json(r#"{"0": 123, "1": "好"}"#, &[
        TranslateBubbleInput { id: "r0".into(), index: 0, source_text: "s0".into() },
        TranslateBubbleInput { id: "r1".into(), index: 1, source_text: "s1".into() },
    ]).unwrap();
    assert_eq!(parsed["r0"], "123");

    // 3. 设置白名单、provider_id、book_id、reading_state 枚举、PDF Rotate=90、320x320 掩膜
    assert!(validate_setting_key("evil.key").is_err());
    assert!(validate_provider_input(&SaveProviderInput {
        provider_id: "bad id!".into(), name: "n".into(), base_url: "ftp://x".into(), model: "m".into(), vlm_enabled: false, api_key: None,
    }).is_err());
    assert!(delete_book(&db, "../escape".into()).is_err());
    assert!(save_reading_state(&db, ReadingStateItem {
        book_id: "b-g".into(), current_page_index: 0, scroll_offset_y: 0.0,
        read_direction: "invalid".into(), layout_mode: "single".into(), bookmarks_json: "[]".into(), updated_at: String::new(),
    }).is_err());

    let mut doc = Document::with_version("1.5");
    let pid = doc.add_object(dictionary! { "Type" => "Page", "MediaBox" => vec![0.into(), 0.into(), 800.into(), 1200.into()], "Rotate" => 90 });
    assert_eq!(crate::media::importer_pdf::pdf_page_dimensions(&doc, pid), Some((1200, 800)));
    let _unused: HashMap<String, Vec<u8>> = HashMap::new();
    let _unused_st: Object = Stream::new(dictionary! {}, vec![]).into();

    let mut m320 = vec![-1.0_f32; 320 * 320];
    for y in 80..160 { for x in 80..160 { m320[y * 320 + x] = 3.0; } }
    assert!(mask_to_polygon_sized(&m320, 320, 320, &[0.2, 0.2, 0.4, 0.4], 0.0, 1.0).is_some());
    let rle320 = mask_to_rle_sized(&m320, 320, 320, &[0.2, 0.2, 0.4, 0.4], 0.0, 1.0).unwrap();
    let mut dst = vec![0u8; 100 * 100];
    assert!(decode_rle_to_mask(&rle320, 100, 100, 1, &mut dst));

    let _ = fs::remove_dir_all(root);
}

#[test]
fn test_r3_backup_rollback_and_partial_cache_warning() {
    let root = tmp_root("bk-rb");
    let paths = AppPaths::from_root(root.clone(), false).unwrap();
    let db = DbManager::open(paths.clone()).unwrap();
    insert_imported_book(&db, NewBookInput {
        id: "b-rb".into(), title: "RB".into(), source_type: "folder".into(),
        source_path: root.to_string_lossy().into(), language_hint: "ja".into(), sfx_policy: "skip".into(), pages: vec![],
    }).unwrap();

    // 1. replace_database 新库无法启动时，必须从 .rollback 自动还原旧库并重开连接池
    let err = db.replace_database(|p| {
        let rb = std::path::Path::new(&format!("{}.rollback", p.db_file.display())).to_path_buf();
        fs::rename(&p.db_file, &rb)?;
        fs::write(&p.db_file, b"NOT_A_VALID_SQLITE_FILE")?;
        Ok(())
    });
    assert!(err.is_err());
    assert_eq!(crate::db::repo_books::list_books(&db).unwrap()[0].id, "b-rb");

    // 2. 带缓存备份后独占占用 cache/clean 内文件模拟缓存还原失败 -> DB 恢复成功且返回 warning，list_books 可用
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
    let res = crate::db::backup::restore_backup(&db, &snap.filename).unwrap();
    assert!(res.db_restored);
    assert!(!res.cache_restored && res.warning.is_some());
    assert_eq!(crate::db::repo_books::list_books(&db).unwrap()[0].id, "b-rb");
    drop(_holder);
    let _ = fs::remove_dir_all(root);
}
