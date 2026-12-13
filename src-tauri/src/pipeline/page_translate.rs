//! 单页翻译请求：解析 LLM 配置后发出本页请求；取消标志置位时直接丢弃在途请求，不等它返回或超时。

use std::sync::Arc;

use super::translation_job::{pending, Action, Job};
use crate::ai::traits::ImageBuffer;
use crate::ai::translate::{ParsedTranslation, TranslatePageContext};
use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::pipeline::cancel_scope;
use crate::pipeline::page_runner::{PageRunConfig, TranslationSource};

pub(crate) async fn request_page_translation(
    db: &Arc<DbManager>,
    cfg: &PageRunConfig<'_>,
    raw_rgb: &Arc<ImageBuffer>,
    target_regions: &[(usize, &RegionItem)],
    context_window: &[TranslatePageContext],
) -> AppResult<ParsedTranslation> {
    let loaded;
    let (llm, template) = match cfg.translation {
        TranslationSource::Resolved(llm, template) => (llm, template),
        TranslationSource::Stored {
            provider_id,
            template_id,
        } => {
            let (db, provider, template) = (
                db.clone(),
                provider_id.map(str::to_owned),
                template_id.map(str::to_owned),
            );
            loaded = tokio::task::spawn_blocking(move || -> AppResult<_> {
                Ok((
                    crate::pipeline::region_ops::resolve_llm_config(&db, provider.as_deref())?,
                    crate::pipeline::region_ops::resolve_template(&db, template.as_deref())?,
                ))
            })
            .await
            .map_err(|e| AppError::Channel(e.to_string()))??;
            (&loaded.0, &loaded.1)
        }
    };
    // 本机服务可能因为闲置被卸载、或用户压根没启动：翻译前先确保它在监听。
    // 没有配置启动命令、或已在监听时这一步不产生任何副作用
    if crate::ai::translate::is_local_loopback_endpoint(&llm.base_url) {
        let (db_c, base_url) = (db.clone(), llm.base_url.clone());
        let command =
            tokio::task::spawn_blocking(move || crate::ai::llm_autostart::launch_command_for(&db_c, &base_url))
                .await
                .unwrap_or(None);
        if command.is_some() {
            let origin = reqwest::Url::parse(&llm.base_url)
                .ok()
                .map(|u| u.origin().ascii_serialization());
            if let Some(origin) = origin {
                let outcome = crate::ai::llm_launcher::ensure_running(&origin, command.as_deref()).await;
                if let crate::ai::llm_launcher::SpawnOutcome::Failed(reason) = outcome {
                    return Err(AppError::Channel(format!("本机翻译服务启动失败: {reason}")));
                }
            }
        }
    }
    tokio::select! {
        biased;
        _ = cancel_scope::wait_canceled() => Err(cancel_scope::canceled_error()),
        result = async {
            let mut combined=ParsedTranslation::default();
            let needs_review = |r: &RegionItem| pending(r) && !super::retry::flag(r,"translation_pending") && !r.translated_text.trim().is_empty();
            let fresh = target_regions.iter().filter(|(_,r)| !needs_review(r)).map(|(_,r)| r.id.clone()).collect();
            super::retry::set_flags(db, fresh, &["translation_pending"], true).await?;
            for resume in [true,false] {
                let (ids,rows):(Vec<_>,Vec<_>)=target_regions.iter().copied().filter(|(_,r)| needs_review(r)==resume).unzip();
                if rows.is_empty(){continue;}
                if resume && !llm.mode.review() {
                    return Err(AppError::Validation("已保留初稿，请选择带校对的方式或使用仅重试校对".into()));
                }
                let job=Job{db,client:cfg.client,cfg:llm,template,glossary:cfg.glossary,image:Some(raw_rgb),
                    action:if resume{Action::Review}else{Action::Translate}};
                let out=job.run(&rows,&ids,context_window).await?;
                if !out.review_missing.is_empty() || out.review_error.is_some() {
                    return Err(AppError::Validation(format!("校对未完成（{} 处），已保留初稿，可仅重试校对。{}",out.review_missing.len(),out.review_error.unwrap_or_default())));
                }
                combined.missing_indices.extend(out.missing_indices);
            }
            Ok(combined)
        } => result,
    }
}
