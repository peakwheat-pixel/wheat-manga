use super::{
    cancel_scope, retry,
    step_progress::report_step,
    translation_state::{fingerprint, is_symbol_only_source, passthrough_symbol_text, save},
    vision_preview,
};
use crate::ai::{traits::ImageBuffer, translate::*};
use crate::db::{
    models::PromptTemplateItem,
    models_pipeline::{GlossaryTermItem, RegionItem},
    DbManager,
};
use crate::error::{AppError, AppResult};
use std::{collections::HashMap, sync::Arc};

pub fn reference(r: &RegionItem) -> Option<String> {
    if r.source_text.trim().is_empty() || retry::flag(r, "ocr_failed") {
        return None;
    }
    let t = r.translated_text.trim();
    Some(
        if t.is_empty() || t.contains("【待人工校对】") || retry::flag(r, "translation_pending") {
            r.source_text.clone()
        } else {
            format!("原文 {} 译文 {t}", r.source_text)
        },
    )
}

pub async fn context(
    db: &Arc<DbManager>,
    book: &str,
    page: &str,
    target: Option<&str>,
) -> AppResult<Vec<TranslatePageContext>> {
    let (db, book, page, target) = (db.clone(), book.to_owned(), page.to_owned(), target.map(str::to_owned));
    tokio::task::spawn_blocking(move || {
        let pages = crate::db::repo_books::list_pages(&db, &book)?;
        let mut ctx: Vec<_> = super::orchestrator::seed_window_from_preceding(&db, &pages, &page).into();
        if let Some(id) = target {
            let rows = crate::db::repo_regions::list_page_regions(&db, &page)?;
            if let Some(i) = rows.iter().position(|r| r.id == id) {
                let lines = rows[i.saturating_sub(3)..(i + 4).min(rows.len())]
                    .iter()
                    .filter(|r| r.id != id)
                    .filter_map(reference)
                    .collect();
                ctx.push(TranslatePageContext {
                    page_label: "邻近对白，仅供参考".into(),
                    lines,
                });
            }
        }
        Ok(ctx)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Translate,
    Review,
    Single,
    Suggest,
    Fill,
    Ocr,
}

pub struct Job<'a> {
    pub db: &'a Arc<DbManager>,
    pub client: &'a reqwest::Client,
    pub cfg: &'a LlmEndpointConfig,
    pub template: &'a PromptTemplateItem,
    pub glossary: &'a [GlossaryTermItem],
    pub image: Option<&'a Arc<ImageBuffer>>,
    pub action: Action,
}

impl Job<'_> {
    pub async fn run(
        &self,
        rows: &[&RegionItem],
        indices: &[usize],
        context: &[TranslatePageContext],
    ) -> AppResult<ParsedTranslation> {
        if rows.len() != indices.len() {
            return Err(AppError::Validation("气泡与编号不匹配".into()));
        }
        let mut result = ParsedTranslation::default();
        let (mut llm_rows, mut llm_ids) = (Vec::new(), Vec::new());
        if self.action == Action::Ocr {
            llm_rows.extend_from_slice(rows);
            llm_ids.extend_from_slice(indices);
        } else {
            let (mut pass_rows, mut pass_map) = (Vec::new(), HashMap::new());
            for (&r, &idx) in rows.iter().zip(indices) {
                if is_symbol_only_source(&r.source_text) {
                    pass_rows.push(r);
                    let text = if matches!(self.action, Action::Review | Action::Suggest)
                        && !r.translated_text.trim().is_empty()
                    {
                        r.translated_text.clone()
                    } else {
                        passthrough_symbol_text(&r.source_text)
                    };
                    pass_map.insert(r.id.clone(), text);
                } else {
                    llm_rows.push(r);
                    llm_ids.push(idx);
                }
            }
            if !pass_rows.is_empty() {
                if self.action != Action::Suggest {
                    let state = if self.action == Action::Review { "completed" } else { "not_required" };
                    save(self.db, &pass_rows, &pass_map, None, state, self.action == Action::Single).await?;
                }
                result.translations.extend(pass_map);
            }
            if llm_rows.is_empty() {
                return Ok(result);
            }
        }
        crate::ai::llm_autostart::prepare(self.db, self.cfg).await?;
        let image = self.image.filter(|_| self.cfg.mode.vision());
        let mut history = context.to_vec();
        let (ordered_rows, ordered_ids) = vision_preview::order_for_vision(&llm_rows, &llm_ids, image.map(Arc::as_ref));
        let batches = vision_preview::batches(&ordered_rows, image.map(Arc::as_ref));
        for (i, range) in batches.iter().enumerate() {
            if let Some(e) = cancel_scope::check_canceled() {
                return Err(e);
            }
            let part = &ordered_rows[range.clone()];
            let ids = &ordered_ids[range.clone()];
            let inputs: Vec<_> = part
                .iter()
                .zip(ids)
                .map(|(r, &index)| TranslateBubbleInput {
                    id: r.id.clone(),
                    index,
                    source_text: r.source_text.clone(),
                })
                .collect();
            let preview = match image {
                Some(im) => Some(vision_preview::preview(im, part, ids).await?),
                None => None,
            };
            let request = TranslationRequest {
                transcribe: self.action == Action::Ocr,
                client: self.client,
                cfg: self.cfg,
                template: self.template,
                glossary: self.glossary,
                context_window: &history,
                bubbles: &inputs,
                preview: preview.as_deref(),
            };
            let pid = &part[0].page_id;
            let only_review = matches!(self.action, Action::Review | Action::Suggest);
            let dry = matches!(self.action, Action::Suggest | Action::Ocr);
            let review = only_review || (self.cfg.mode.review() && !dry);
            let single = self.action == Action::Single;
            let message = format!(
                "{} · 第 {}/{} 批 · {} 个气泡",
                self.cfg.mode.label(),
                i + 1,
                batches.len(),
                part.len()
            );
            super::translation_stats::record(|s| {
                s.batches += 1;
                s.mode = Some(self.cfg.mode.label().into());
            });
            crate::logging::log_info("translate", "batch", &message);
            let mut drafts = HashMap::new();
            if only_review {
                for r in part {
                    drafts.insert(r.id.clone(), r.translated_text.clone());
                }
            } else {
                report_step("translate", "started", None, Some(pid), &message);
                let mut first = Box::pin(request.round(None)).await?;
                for (r, index) in part.iter().zip(ids) {
                    if first
                        .translations
                        .get(&r.id)
                        .is_some_and(|t| t.contains("【待人工校对】"))
                    {
                        first.translations.remove(&r.id);
                        first.missing_indices.push(*index);
                    }
                }
                result.missing_indices.extend(first.missing_indices);
                drafts = first.translations;
                if !dry {
                    save(
                        self.db,
                        part,
                        &drafts,
                        None,
                        if review { "pending" } else { "not_required" },
                        single,
                    )
                    .await?;
                }
            }
            let mut halt_batches = false;
            if review && !drafts.is_empty() {
                super::translation_stats::record(|s| s.review_pending += drafts.len());
                let label = if self.cfg.mode.vision() {
                    "图文校对"
                } else {
                    "文字校对"
                };
                report_step(
                    "translate",
                    "started",
                    None,
                    Some(pid),
                    &format!("正在进行{label} · 第 {}/{} 批", i + 1, batches.len()),
                );
                let mut good = HashMap::new();
                match Box::pin(request.round(Some(&drafts))).await {
                    Ok(out) => {
                        good = out.translations;
                        if result.review_error.is_none() {
                            result.review_error = out.review_error;
                        }
                    }
                    Err(e) => {
                        if cancel_scope::is_cancel_error(&e) {
                            return Err(e);
                        }
                        halt_batches = super::circuit_breaker::is_service_level_failure(&e);
                        if result.review_error.is_none() {
                            result.review_error = Some(e.to_string());
                        }
                    }
                }
                good.retain(|_, s| !s.contains("【待人工校对】"));
                let mut failed = HashMap::new();
                for (r, index) in part.iter().zip(ids) {
                    if let Some(t) = drafts.get(&r.id).filter(|_| !good.contains_key(&r.id)) {
                        failed.insert(r.id.clone(), t.clone());
                        result.review_missing.push(*index);
                    }
                }
                if !dry {
                    save(self.db, part, &good, Some(&drafts), "completed", single).await?;
                    save(self.db, part, &failed, Some(&drafts), "failed", single).await?;
                }
                super::translation_stats::record(|s| {
                    s.reviewed += good.len();
                    s.review_pending -= good.len();
                });
                if dry {
                    drafts = good;
                } else {
                    drafts.extend(good);
                }
            }
            let lines = part
                .iter()
                .filter_map(|r| drafts.get(&r.id).map(|t| format!("{} → {t}", r.source_text)))
                .collect();
            if history.len() > 4 {
                history.remove(0);
            }
            history.push(TranslatePageContext {
                page_label: "本页前段".into(),
                lines,
            });
            result.translations.extend(drafts);
            if halt_batches {
                break;
            }
        }
        Ok(result)
    }
}

pub fn pending(r: &RegionItem) -> bool {
    serde_json::from_str::<serde_json::Value>(&r.style_json)
        .ok()
        .is_some_and(|v| matches!(v["review_status"].as_str(), Some("pending" | "failed"))
            && v["review_hash"] == fingerprint(&r.id, &r.source_text, &r.translated_text))
}

pub async fn read_image(db: &Arc<DbManager>, pid: &str) -> AppResult<Arc<ImageBuffer>> {
    let (db, pid) = (db.clone(), pid.to_string());
    tokio::task::spawn_blocking(move || {
        super::mask_utils::decode_rgb_image(&crate::media::reader::read_page_raw(&db, &pid)?.bytes).map(Arc::new)
    })
    .await
    .map_err(|e| AppError::Channel(e.to_string()))?
}
