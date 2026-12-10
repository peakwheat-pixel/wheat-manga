//! G16 审核修复回归（NM-091）：只加译文锁的框在整卷流水线、失败页重试这两条端到端路径上的保护，
//! 以及整页锁定对批量流水线的拦截。仓储层与单框操作的同类用例在 `g16_lock_translation.rs`。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use rusqlite::params;

use super::pipeline_support::{
    llm, mark_translate_resume, mock_reg, only_page, run_staggered, setup_book, spawn_mock, tpl, FixedOcr, OkInp,
    SameThreeBoxes, GLOSSARY_PROMPT_MARK,
};
use crate::ai::engine_hub::EngineHub;
use crate::ai::traits::InpaintStrategy;
use crate::db::repo_books::list_books;
use crate::db::repo_regions::list_page_regions;
use crate::db::repo_workbench_sync::set_page_locked;
use crate::db::DbManager;
use crate::pipeline::page_runner::{run_single_page, PageRunConfig, TranslationSource};
use crate::pipeline::retypeset::{apply_typeset_to_page, run_retypeset_page};

const LOCKED_TEXT: &str = "人工校对过的译文";
/// 三个框的译文，键是请求里的气泡序号
const REPLIES: &str = r#"{"choices":[{"message":{"content":"{\"0\":\"訳0\",\"1\":\"訳1\",\"2\":\"訳2\"}"}}]}"#;

fn lines() -> Vec<&'static str> {
    vec!["LOCKED-SRC", "FREE-SRC", "PLAIN-SRC"]
}

/// 给第一个框加译文锁并写入人工译文，返回它的 id
fn lock_first_box(db: &Arc<DbManager>, pid: &str) -> String {
    let first = list_page_regions(db, pid).unwrap();
    let id = first[0].id.clone();
    let target = id.clone();
    db.write(move |conn| {
        conn.execute(
            "UPDATE regions SET translated_text = ?2, translation_locked = 1 WHERE id = ?1",
            params![target, LOCKED_TEXT],
        )?;
        Ok(())
    }).unwrap();
    id
}

fn is_replies(body: &str) -> (u16, Option<u64>, String, u64) {
    if body.contains(GLOSSARY_PROMPT_MARK) { (200, None, "[]".to_string(), 0) } else { (200, None, REPLIES.to_string(), 0) }
}

fn unlocked_texts(db: &Arc<DbManager>, pid: &str, locked: &str) -> Vec<String> {
    list_page_regions(db, pid).unwrap().iter().filter(|r| r.id != locked).map(|r| r.translated_text.clone()).collect()
}

fn assert_locked_box_survived(db: &Arc<DbManager>, pid: &str, locked: &str) {
    let first = list_page_regions(db, pid).unwrap().into_iter().find(|r| r.id == locked).expect("译锁框必须还在");
    assert_eq!((first.translated_text.as_str(), first.translation_locked), (LOCKED_TEXT, true), "流水线不得改动译锁框的译文");
    let others = unlocked_texts(db, pid, locked);
    assert_eq!(others.len(), 2);
    assert!(others.iter().all(|t| t.starts_with("訳")), "其余框应被翻译: {others:?}");
}

/// 矩阵第 3 行（端到端）：整卷流水线写回译文时，只加译文锁的框原样保留，其余框照常翻译
#[test]
fn g16_pipeline_rerun_keeps_translation_locked_text() {
    let (_root, db, bid, pid) = setup_book("g16-rerun", &lines());
    mark_translate_resume(&db, &bid, &pid);
    let locked = lock_first_box(&db, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, body| is_replies(body)));

    let (summary, _) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &llm(base_url));

    assert_eq!(summary.succeeded, 1, "{summary:?}");
    assert_locked_box_survived(&db, &pid, &locked);
    assert_eq!(requests.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|b| b.contains("FREE-SRC")).count(), 1, "其余框应进入翻译请求");
}

/// 矩阵第 5 行：「重跑失败页」会从检测开始整页重来（重新检测 → OCR → 翻译 → 擦除），
/// 只加译文锁的框在这条路上每一步都被跳过：不被新检测结果替换或叠框，原文、译文都不动
#[test]
fn g16_retry_failed_keeps_translation_locked_text() {
    let (_root, db, bid, pid) = setup_book("g16-retry", &lines());
    mark_translate_resume(&db, &bid, &pid);
    // 上一轮这一页翻译失败
    db.write({
        let pid = pid.clone();
        move |conn| {
            conn.execute(
                "UPDATE pages SET status = 'failed', translate_status = 'failed', error_stage = 'translate', error_message = '上一轮失败' WHERE id = ?1",
                params![pid],
            )?;
            Ok(())
        }
    }).unwrap();
    let locked = lock_first_box(&db, &pid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    hub.seed_mock_engines(
        Some("d"), Some(Arc::new(SameThreeBoxes)), Some("o"), Some(Arc::new(FixedOcr("识别出的原文"))), Some("i"), Some(Arc::new(OkInp)),
    );
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, body| is_replies(body)));
    let book = list_books(&db).unwrap().into_iter().next().expect("书应存在");
    let (registry, endpoint, template, client) = (mock_reg(), llm(base_url), tpl(), reqwest::Client::new());
    let cfg = PageRunConfig {
        book: &book, registry: &registry, hub: &hub, client: &client,
        translation: TranslationSource::Resolved(&endpoint, &template),
        glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None,
        retry_only_failed_branch: true, only_branch: None,
        active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i"),
    };

    rt.block_on(run_single_page(&db, &only_page(&db, &bid), &[], &cfg)).expect("重试应成功");

    assert_eq!(only_page(&db, &bid).translate_status, "done");
    assert_locked_box_survived(&db, &pid, &locked);
    let after = list_page_regions(&db, &pid).unwrap();
    let first = after.iter().find(|r| r.id == locked).expect("译锁框必须还是原来那一个");
    assert_eq!(first.source_text, "LOCKED-SRC", "重新检测与 OCR 写回都不得改动译锁框");
    assert_eq!(after.len(), 3, "译锁框的位置不得叠框，其余两处文字各一个框");
    assert!(!requests.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "失败页应重新请求翻译");
}

/// 矩阵第 1、3、4 行的整页锁：整页锁定后批量流水线直接跳过这一页，不发出任何请求，气泡一字不动
#[test]
fn g16_page_lock_blocks_pipeline_page() {
    let (_root, db, bid, pid) = setup_book("g16-page-lock", &lines());
    mark_translate_resume(&db, &bid, &pid);
    db.write({
        let pid = pid.clone();
        move |conn| {
            conn.execute("UPDATE regions SET translated_text = '既有译文' WHERE page_id = ?1", params![pid])?;
            Ok(())
        }
    }).unwrap();
    set_page_locked(&db, pid.clone(), true).unwrap();
    let before = format!("{:?}", list_page_regions(&db, &pid).unwrap());
    let page_before = only_page(&db, &bid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, body| is_replies(body)));

    let (summary, _) = run_staggered(&rt, &db, &hub, &Arc::new(AtomicBool::new(false)), &bid, &llm(base_url));

    assert!(requests.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "整页锁定的页不应产生任何请求");
    assert_eq!(format!("{:?}", list_page_regions(&db, &pid).unwrap()), before, "整页锁定时气泡不得有任何改动");
    assert_eq!(only_page(&db, &bid).updated_at, page_before.updated_at, "整页锁定时页面记录不得被改写");
    assert_eq!((summary.succeeded, summary.failed), (0, 0), "{summary:?}");
}

/// 矩阵第 1–4 行的页级入口：整卷流水线最终逐页调用的 `run_single_page` 遇到整页锁定的页直接返回既有原文，
/// 不加载引擎、不发出请求，气泡与页面记录一字不动（没有注入任何引擎，误跑检测会直接失败）
#[test]
fn g16_page_locked_page_is_skipped_by_run_single_page() {
    let (_root, db, bid, pid) = setup_book("g16-single-locked", &lines());
    set_page_locked(&db, pid.clone(), true).unwrap();
    let before = format!("{:?}", list_page_regions(&db, &pid).unwrap());
    let page_before = only_page(&db, &bid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let hub = Arc::new(EngineHub::new());
    let (base_url, requests) = spawn_mock(&rt, Arc::new(|_, body| is_replies(body)));
    let book = list_books(&db).unwrap().into_iter().next().expect("书应存在");
    let (registry, endpoint, template, client) = (mock_reg(), llm(base_url), tpl(), reqwest::Client::new());
    let cfg = PageRunConfig {
        book: &book, registry: &registry, hub: &hub, client: &client,
        translation: TranslationSource::Resolved(&endpoint, &template),
        glossary: &[], strategy: InpaintStrategy::Lama, mask_dilate_offset: 0, detector_conf_threshold: None,
        retry_only_failed_branch: false, only_branch: None,
        active_detector: Some("d"), active_ocr: Some("o"), active_inpaint: Some("i"),
    };

    let mut sources = rt.block_on(run_single_page(&db, &only_page(&db, &bid), &[], &cfg)).expect("整页锁定的页应被跳过");

    sources.sort();
    assert_eq!(sources, ["FREE-SRC", "LOCKED-SRC", "PLAIN-SRC"], "只返回既有原文");
    assert!(requests.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "整页锁定的页不应产生任何请求");
    assert_eq!(format!("{:?}", list_page_regions(&db, &pid).unwrap()), before, "整页锁定时气泡不得有任何改动");
    assert_eq!(only_page(&db, &bid).updated_at, page_before.updated_at, "整页锁定时页面记录不得被改写");
}

/// 矩阵第 11、12 行的整页锁：工作台入口与流水线入口共用的自动排版对整页锁定的页直接跳过
#[test]
fn g16_retypeset_skips_page_locked_page() {
    let (_root, db, bid, pid) = setup_book("g16-retypeset-locked", &lines());
    // 对照：没锁定时两个入口共用的函数会重排版，气泡被写入排版样式
    assert_eq!(apply_typeset_to_page(&db, &pid, false).unwrap(), 3, "未锁定的页应照常重排版");
    assert!(list_page_regions(&db, &pid).unwrap().iter().all(|r| r.style_json.contains("block_align")), "未锁定的页应写入排版样式");

    set_page_locked(&db, pid.clone(), true).unwrap();
    let before = format!("{:?}", list_page_regions(&db, &pid).unwrap());
    let page_before = only_page(&db, &bid);
    let rt = tokio::runtime::Runtime::new().unwrap();
    // 流水线入口的返回值是该页的原文列表，与是否排版无关；是否跳过要看改动数与气泡、页面记录有没有被改写
    assert_eq!(rt.block_on(run_retypeset_page(&db, &pid)).unwrap().len(), 3);
    assert_eq!(apply_typeset_to_page(&db, &pid, false).unwrap(), 0, "整页锁定的页不应重排版");
    assert_eq!(format!("{:?}", list_page_regions(&db, &pid).unwrap()), before, "整页锁定时排版样式不得改动");
    assert_eq!(only_page(&db, &bid).updated_at, page_before.updated_at, "整页锁定时页面记录不得被改写");
}
