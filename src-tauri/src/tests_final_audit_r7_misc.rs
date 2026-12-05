//! 第七轮：导出与流水线互斥（P1-Y）、翻译响应上限（P2-M）、全卷字符种类上限（P2-L）的反例固化

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

use crate::ai::engine_hub::EngineHub;
use crate::ai::translate::{post_chat_completion, LlmEndpointConfig};
use crate::db::repo_books::list_pages;
use crate::export::pdf_text::{compile_page_text, PdfTextRun, TextCatalog};
use crate::export::{BeginExportInput, ExportManager};
use crate::media::reader::read_page_raw;
use crate::state::AppState;
use crate::tests_final_audit::tmp_fa;
use crate::tests_final_audit_r7::{imported_book, page};

fn app_state(db: &Arc<crate::db::DbManager>) -> AppState {
    AppState {
        db: db.clone(),
        model_registry: Arc::new(RwLock::new(Vec::new())),
        engine_hub: Arc::new(EngineHub::new()),
        pipeline_cancel: Arc::new(AtomicBool::new(false)),
        pipeline_lock: Arc::new(Mutex::new(())),
        pipeline_lock_holder: Arc::new(RwLock::new(None)),
        export_manager: Arc::new(ExportManager::new()),
    }
}

/// 导出会话从开始到结束一直持有流水线锁：期间流水线与精修写入被拒，页面不会在导出途中被改写而图文错版；
/// 流水线运行时同样不能开始导出
#[test]
fn test_r7_p1_y_export_session_and_pipeline_exclude_each_other() {
    let (root, _, db) = tmp_fa("r7-export-lease");
    let book = imported_book(&root, &db);
    let state = app_state(&db);
    let input = || BeginExportInput {
        book_id: book.id.clone(), export_format: "zip".into(), image_format: "png".into(),
        output_path: root.join("out.zip").to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    };
    // 与命令层一致：取不到导出锁就不能开会话
    let begin = || state.export_manager.begin_with_lease(&state.db, input(), state.acquire_export()?);

    let sid = begin().expect("空闲时应能开始导出");
    let err = state.try_acquire_lock("流水线", "运行流水线").err().expect("导出期间不得启动流水线");
    assert!(err.to_string().contains("导出"), "提示应点明占用者：{err}");
    assert!(begin().is_err(), "同一时间只允许一个导出会话");
    state.export_manager.cancel_session(&sid);
    state.try_acquire_lock("流水线", "运行流水线").expect("会话结束后锁应立即归还");

    let _running = state.try_acquire_lock("流水线", "运行流水线").unwrap();
    assert!(begin().is_err(), "流水线或编辑进行中不得开始导出");
    drop(db);
    let _ = std::fs::remove_dir_all(root);
}

async fn read_request(stream: &mut TcpStream) {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 16384]);
    loop {
        let n = stream.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
        let len = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
            .unwrap_or(0);
        if buf.len() >= head_end + 4 + len {
            return;
        }
    }
}

fn endpoint(rt: &tokio::runtime::Runtime, respond: impl Fn() -> Vec<u8> + Send + 'static) -> LlmEndpointConfig {
    let lis = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = lis.local_addr().unwrap();
    rt.spawn(async move {
        while let Ok((mut stream, _)) = lis.accept().await {
            let body = respond();
            tokio::spawn(async move {
                read_request(&mut stream).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });
    LlmEndpointConfig { base_url: format!("http://{addr}/v1"), model: "m".into(), api_key: None, vlm_enabled: false, timeout_secs: 15 }
}

const OK_BODY: &str = r#"{"choices":[{"message":{"content":"ok"}}]}"#;

fn oversized(declared: bool) -> Vec<u8> {
    let head = match declared {
        true => "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9437184\r\n\r\n".to_string(),
        false => "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n".to_string(),
    };
    let mut out = head.into_bytes();
    let block = [b'x'; 1024 * 1024];
    for _ in 0..9 {
        if declared {
            out.extend_from_slice(&block);
        } else {
            out.extend_from_slice(format!("{:x}\r\n", block.len()).as_bytes());
            out.extend_from_slice(&block);
            out.extend_from_slice(b"\r\n");
        }
    }
    out
}

/// 翻译接口的响应体有上限：声明超限的与不声明长度、边读边超的流都必须中止，不能把任意大的响应读进内存
#[test]
fn test_r7_p2_m_oversized_translation_response_is_cut_off() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let client = reqwest::Client::new();
    let body = serde_json::json!({ "model": "m", "messages": [] });
    let small = endpoint(&rt, || {
        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{OK_BODY}", OK_BODY.len()).into_bytes()
    });
    assert_eq!(rt.block_on(post_chat_completion(&client, &small, &body)).unwrap(), "ok");

    for declared in [true, false] {
        let cfg = endpoint(&rt, move || oversized(declared));
        let err = rt.block_on(post_chat_completion(&client, &cfg, &body)).err().expect("超大响应必须被拒绝");
        assert!(err.to_string().contains("超出上限"), "{err}");
    }
}

/// 全卷可检索字符种类有上限：超过后必须报错要求分卷，不能静默丢字
#[test]
fn test_r7_p2_l_too_many_distinct_characters_is_reported_not_dropped() {
    // 0xE000 起连续 65001 个合法码点（避开了 UTF-16 代理区）
    let text: String = (0u32..65_001).map(|i| char::from_u32(0xE000 + i).unwrap()).collect();
    let run = PdfTextRun {
        text: text.clone(), x: 0.0, y: 0.0, font_size: 10.0, rotation: 0.0, vertical: false, step_y: 12.0, advances: vec![1.0; 65_001],
    };
    let mut catalog = TextCatalog::new();
    compile_page_text(Some(&[run.clone()]), &[], &mut catalog);
    assert!(catalog.overflowed(), "第 65001 种字符必须记为溢出");
    assert_eq!(catalog.max_cid() as usize, 65_000);

    let (root, _, db) = tmp_fa("r7-cid-overflow");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    assert_eq!(list_pages(&db, &book.id).unwrap().len(), 1);
    let mgr = ExportManager::new();
    let sid = mgr.begin_session(&db, BeginExportInput {
        book_id: book.id.clone(), export_format: "pdf".into(), image_format: "png".into(),
        output_path: root.join("out.pdf").to_string_lossy().to_string(), upscale_enabled: false, include_text: true,
    }).unwrap();
    mgr.set_page_text(&db, &sid, 0, p.id.clone(), vec![run]).unwrap();
    mgr.append_page(&db, &sid, 0, p.id.clone(), 40, 40, read_page_raw(&db, &p.id).unwrap().bytes, None).unwrap();
    let err = mgr.finalize_session(&db, &sid).err().expect("字符种类超限的导出必须失败");
    assert!(err.to_string().contains("65000"), "{err}");
    drop(db);
    let _ = std::fs::remove_dir_all(root);
}

/// 写回译文与落盘页面状态在同一事务里：页面状态这一步失败时，译文与待翻标志都必须原样保留，
/// 不能留下「译文已写入、页面仍是 pending」的半完成状态（那会让漏翻的页面从「重跑失败页」里消失）
#[test]
fn test_r7_translation_writeback_and_page_state_commit_together() {
    use crate::db::models_workbench::CreateRegionInput;
    use crate::db::repo_page_status::{commit_page_translation, BranchState};
    use crate::db::repo_regions::list_page_regions;
    use crate::db::repo_workbench::create_region;
    let (root, _, db) = tmp_fa("r7-atomic-translation");
    let book = imported_book(&root, &db);
    let p = page(&db, &book.id);
    let r = create_region(&db, CreateRegionInput {
        page_id: p.id.clone(), bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.3, bbox_h: 0.3, in_bubble: true, is_sfx: false,
        writing_mode: "horizontal".into(), source_text: Some("原文".into()), translated_text: None,
    }).unwrap();
    let (rid, pid) = (r.id.clone(), p.id.clone());
    db.write(move |c| {
        c.execute("UPDATE regions SET style_json = '{\"translation_pending\":true}' WHERE id = ?1", [rid])?;
        Ok(())
    }).unwrap();

    // 页面不存在：第二步失败，第一步必须随之回滚
    commit_page_translation(&db, "no-such-page".into(), vec![(r.id.clone(), "译文".into())], BranchState::Done, None).unwrap_err();
    let rows = list_page_regions(&db, &p.id).unwrap();
    assert!(rows[0].translated_text.is_empty() && rows[0].style_json.contains("translation_pending"), "失败时不得写入译文或清除标志");

    // 正常路径：译文、待翻标志与页面状态一起生效
    commit_page_translation(&db, pid, vec![(r.id.clone(), "译文".into())], BranchState::Done, None).unwrap();
    let rows = list_page_regions(&db, &p.id).unwrap();
    assert_eq!(rows[0].translated_text, "译文");
    assert!(!rows[0].style_json.contains("translation_pending"));
    assert_eq!(page(&db, &book.id).translate_status, "done");
    drop(db);
    let _ = std::fs::remove_dir_all(root);
}
