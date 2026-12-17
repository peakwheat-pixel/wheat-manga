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
    raw_rgb: Option<&Arc<ImageBuffer>>,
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
    // 延迟读取供应商时，按实际地址选择客户端，保证回环请求不经过系统代理。
    let resolved_client;
    let client = match cfg.translation {
        TranslationSource::Stored { .. } => {
            resolved_client = crate::security::endpoint::client_for_url(&llm.base_url)?;
            &resolved_client
        }
        TranslationSource::Resolved(..) => cfg.client,
    };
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
                let job=Job{db,client,cfg:llm,template,glossary:cfg.glossary,image:raw_rgb,
                    action:if resume{Action::Review}else{Action::Translate}};
                let out=Box::pin(job.run(&rows,&ids,context_window)).await?;
                if !out.review_missing.is_empty() || out.review_error.is_some() {
                    return Err(AppError::Validation(format!("校对未完成（{} 处），已保留初稿，可仅重试校对。{}",out.review_missing.len(),out.review_error.unwrap_or_default())));
                }
                combined.missing_indices.extend(out.missing_indices);
            }
            Ok(combined)
        } => result,
    }
}
