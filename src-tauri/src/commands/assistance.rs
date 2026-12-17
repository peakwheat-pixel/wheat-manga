use crate::ai::{glossary::filter_confirmed_glossary, traits::ImageBuffer};
use crate::db::{models_pipeline::RegionItem, repo_books, repo_glossary, repo_regions};
use crate::error::{AppError, AppResult};
use crate::pipeline::{
    mask_utils::crop_region_rgb,
    region_ops,
    translation_job::{self, Action, Job},
};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::sync::{atomic::Ordering, Arc};
use tauri::State;

#[derive(Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Review,
    Retry,
    Fill,
    LocalOcr,
    VisionOcr,
}

#[derive(Serialize, Deserialize)]
pub struct Suggestion {
    id: String,
    page: i64,
    before: String,
    after: String,
    version: String,
    ocr: bool,
    manual: bool,
}
#[derive(Serialize, Default)]
pub struct Report {
    changes: Vec<Suggestion>,
    processed: usize,
    skipped: usize,
    failed: usize,
    saved: usize,
    warning: Option<String>,
}

async fn local(
    state: &AppState,
    image: Arc<ImageBuffer>,
    rows: &[&RegionItem],
    lang: String,
) -> AppResult<std::collections::HashMap<String, String>> {
    let registry = super::registry_snapshot::snapshot_registry(state).await?;
    let hub = state.engine_hub.clone();
    let cancel = state.pipeline_cancel.clone();
    let pref = region_ops::resolve_active_models(&state.db).1;
    let boxes: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32],
            )
        })
        .collect();
    tokio::task::spawn_blocking(move || {
        let engine = hub.get_ocr_with_pref(&registry, pref.as_deref())?;
        let mut out = std::collections::HashMap::new();
        for batch in boxes.chunks(8) {
            if cancel.load(Ordering::Relaxed) {
                return Err(AppError::Validation("已取消本地识别".into()));
            }
            let crops: Vec<_> = batch.iter().map(|(_, b)| crop_region_rgb(&image, *b, 6)).collect();
            for ((id, _), result) in batch.iter().zip(engine.recognize_batch_checked(&crops, &lang)?) {
                if let Ok(t) = result {
                    if !t.trim().is_empty() {
                        out.insert(id.clone(), t.trim().to_string());
                    }
                }
            }
        }
        hub.touch_activity();
        Ok(out)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[tauri::command]
pub async fn translation_assist(
    state: State<'_, AppState>,
    book_id: String,
    page_ids: Vec<String>,
    region_id: Option<String>,
    task: Task,
    provider_id: String,
    template_id: String,
    expected: Option<super::provider_store::ExpectedProvider>,
) -> AppResult<Report> {
    run(&state, book_id, page_ids, region_id, task, provider_id, template_id, expected).await
}

pub(crate) async fn run(
    state: &AppState, book_id: String, page_ids: Vec<String>, region_id: Option<String>,
    task: Task, provider_id: String, template_id: String, expected: Option<super::provider_store::ExpectedProvider>,
) -> AppResult<Report> {
    let _guard = state.try_acquire_lock("翻译辅助", "执行辅助任务")?;
    state.pipeline_cancel.store(false, Ordering::Relaxed);
    let db = &state.db;
    let book = repo_books::get_book_summary(db, &book_id)?.ok_or_else(|| AppError::NotFound("书籍不存在".into()))?;
    let pages = repo_books::list_pages(db, &book_id)?;
    let ocr = matches!(task, Task::LocalOcr | Task::VisionOcr);
    let remote = if task == Task::LocalOcr {
        None
    } else {
        super::provider_store::verify_selection(db, Some(&provider_id), expected)?;
        let cfg = region_ops::resolve_llm_config(db, Some(&provider_id))?;
        if task == Task::VisionOcr && !cfg.mode.vision() {
            return Err(AppError::Validation("视觉纠错需要已授权的图文方式".into()));
        }
        let client = crate::security::endpoint::client_for_url(&cfg.base_url)?;
        let mut template = region_ops::resolve_template(db, Some(&template_id))?;
        if ocr {
            template.system_prompt = "按图中编号逐字抄录原文，纠正明显的 OCR 错误。禁止翻译或解释。".into();
            template.user_prompt = "只返回各编号的识别原文。".into();
        }
        Some((cfg, client, template))
    };
    let terms = filter_confirmed_glossary(&repo_glossary::list_glossary_terms(db, Some(&book_id))?);
    let mut report = Report::default();
    for page in pages.iter().filter(|p| page_ids.contains(&p.id)) {
        if state.pipeline_cancel.load(Ordering::Relaxed) {
            return Err(AppError::Validation("已取消，已保存的结果保留".into()));
        }
        let all = repo_regions::list_page_regions(db, &page.id)?;
        let mut rows = vec![];
        let mut indices = vec![];
        for (index, r) in all.iter().enumerate() {
            if region_id.as_ref().is_some_and(|id| id != &r.id) {
                continue;
            }
            let eligible = !page.page_locked
                && !r.translation_locked
                && if ocr {
                    !r.region_locked
                } else {
                    !r.source_text.trim().is_empty()
                        && !crate::pipeline::retry::flag(r, "ocr_failed")
                        && !(book.sfx_policy == "skip" && r.is_sfx)
                        && match task {
                            Task::Fill => {
                                (r.translated_text.trim().is_empty()
                                    || (!r.manual_edited
                                        && (crate::pipeline::retry::flag(r, "translation_pending")
                                            || r.translated_text.contains("【待人工校对】"))))
                                    && !terms
                                        .iter()
                                        .any(|g| g.is_do_not_translate && crate::ai::translate::term_eq_ci(&g.source_term, &r.source_text))
                            }
                            Task::Retry => translation_job::pending(r) && !r.translated_text.trim().is_empty(),
                            _ => !r.translated_text.trim().is_empty() && !r.translated_text.contains("【待人工校对】"),
                        }
                };
            if eligible {
                rows.push(r);
                indices.push(index);
            } else {
                report.skipped += 1;
            }
        }
        if rows.is_empty() {
            continue;
        }
        let image = if remote.as_ref().is_none_or(|(cfg, _, _)| cfg.mode.vision()) {
            Some(translation_job::read_image(db, &page.id).await?)
        } else {
            None
        };
        let texts = if let Some((cfg, client, template)) = &remote {
            let ctx = if ocr {
                vec![]
            } else {
                translation_job::context(db, &book_id, &page.id, region_id.as_deref()).await?
            };
            let action = match task {
                Task::Fill => Action::Fill,
                Task::VisionOcr => Action::Ocr,
                _ => Action::Suggest,
            };
            if task == Task::Fill {
                crate::pipeline::retry::set_flags(
                    db,
                    rows.iter().map(|r| r.id.clone()).collect(),
                    &["translation_pending"],
                    true,
                )
                .await?;
            }
            let job = Job {
                db,
                client,
                cfg,
                template,
                glossary: if ocr { &[] } else { &terms },
                image: image.as_ref(),
                action,
            };
            let out = tokio::select! {
                res=Box::pin(job.run(&rows,&indices,&ctx))=>res,
                _=async {while !state.pipeline_cancel.load(Ordering::Relaxed){
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }}=>Err(AppError::Validation("已取消，已保存的初稿保留".into()))
            };
            if task == Task::Fill {
                crate::pipeline::translation_state::refresh(db, &page.id)?;
            }
            let out = match out {
                Ok(out) => out,
                Err(e) if !report.changes.is_empty() || report.saved > 0 => {
                    report.warning = Some(format!("任务提前结束，以下为此前已取得的结果。{e}"));
                    break;
                }
                Err(e) => return Err(e),
            };
            if let Some(e) = out.review_error {
                report.warning = Some(format!("校对中断，已保留原译文或初稿。{e}"));
            }
            if task == Task::Fill {
                report.failed += out.review_missing.len();
            }
            out.translations
        } else {
            local(state, image.unwrap(), &rows, book.language_hint.clone()).await?
        };
        report.processed += rows.len();
        for r in rows {
            let Some(t) = texts.get(&r.id) else {
                report.failed += 1;
                continue;
            };
            if task == Task::Fill {
                report.saved += 1;
                continue;
            }
            let before = if ocr { &r.source_text } else { &r.translated_text };
            if before != t || (!ocr && translation_job::pending(r)) {
                report.changes.push(Suggestion {
                    id: r.id.clone(),
                    page: page.page_index + 1,
                    before: before.clone(),
                    after: t.clone(),
                    version: r.updated_at.clone(),
                    ocr,
                    manual: r.manual_edited,
                });
            }
        }
        if report.warning.is_some() { break; }
    }
    Ok(report)
}

#[tauri::command]
pub fn apply_suggestions(state: State<'_, AppState>, changes: Vec<Suggestion>) -> AppResult<usize> {
    let _guard = state.try_acquire_lock("应用建议", "保存修改")?;
    apply(&state.db, changes)
}

pub(crate) fn apply(db: &crate::db::DbManager, changes: Vec<Suggestion>) -> AppResult<usize> {
    db.write(move|c|{
        let tx=c.transaction()?;
        let mut count=0;
        let mut pages=std::collections::HashSet::<String>::new();
        for s in changes {
            let now=chrono::Utc::now().to_rfc3339();
            let sql=if s.ocr {
                "UPDATE regions SET source_text=?1,style_json=json_remove(style_json,'$.ocr_failed','$.review_status','$.review_hash'),
                manual_edited=1,updated_at=?2 WHERE region_locked=0 AND source_text=?3"
            }else{
                "UPDATE regions SET translated_text=?1,style_json=json_set(json_remove(style_json,'$.translation_pending'),'$.review_status','completed'),
                manual_edited=CASE WHEN ?1=?3 THEN manual_edited ELSE 1 END,updated_at=?2 WHERE translated_text=?3"
            };
            let sql=format!("{sql} AND id=?4 AND updated_at=?5 AND translation_locked=0
                AND EXISTS(SELECT 1 FROM pages p WHERE p.id=regions.page_id AND p.page_locked=0)");
            if s.after.trim().is_empty() || tx.execute(&sql,rusqlite::params![s.after,now,s.before,s.id,s.version])?!=1 {
                return Err(AppError::Validation("内容或锁已变化，未应用建议，请重新预览".into()));
            }
            if !s.ocr {
                pages.insert(tx.query_row("SELECT page_id FROM regions WHERE id=?1",[&s.id],|row|row.get(0))?);
            }
            if s.before!=s.after {count+=1;}
        }
        for pid in pages {
            crate::pipeline::translation_state::reconcile(&tx,&pid,&chrono::Utc::now().to_rfc3339())?;
        }
        tx.commit()?;
        Ok(count)
    })
}
