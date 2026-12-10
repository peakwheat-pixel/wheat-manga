//! 单页翻译请求：解析 LLM 配置后发出本页请求；取消标志置位时直接丢弃在途请求，不等它返回或超时。

use std::sync::Arc;

use crate::ai::traits::ImageBuffer;
use crate::ai::translate::{translate_page_bubbles, ParsedTranslation, TranslateBubbleInput, TranslatePageContext};
use crate::db::models_pipeline::RegionItem;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::pipeline::cancel_scope;
use crate::pipeline::page_runner::{PageRunConfig, TranslationSource};
use crate::pipeline::vlm_overlay::{render_numbered_boxes, VlmBoxLabel};

pub(crate) async fn request_page_translation(
    db: &Arc<DbManager>,
    cfg: &PageRunConfig<'_>,
    raw_rgb: &Arc<ImageBuffer>,
    target_regions: &[&RegionItem],
    to_trans: &[TranslateBubbleInput],
    context_window: &[TranslatePageContext],
) -> AppResult<ParsedTranslation> {
    let loaded;
    let (llm, template) = match cfg.translation {
        TranslationSource::Resolved(llm, template) => (llm, template),
        TranslationSource::Stored { provider_id, template_id } => {
            let (db, provider, template) = (db.clone(), provider_id.map(str::to_owned), template_id.map(str::to_owned));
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
    let vlm_img = if llm.vlm_enabled {
        // 在整页上画带编号的框是纯 CPU 的图像处理，放进阻塞线程池，不占异步运行时线程
        let labels: Vec<VlmBoxLabel> = target_regions.iter().enumerate()
            .map(|(index, r)| VlmBoxLabel { index, bbox: [r.bbox_x as f32, r.bbox_y as f32, r.bbox_w as f32, r.bbox_h as f32] })
            .collect();
        let raw = Arc::clone(raw_rgb);
        tokio::task::spawn_blocking(move || render_numbered_boxes(&raw, &labels))
            .await
            .map_err(|e| AppError::Channel(e.to_string()))?
    } else {
        None
    };
    tokio::select! {
        biased;
        _ = cancel_scope::wait_canceled() => Err(cancel_scope::canceled_error()),
        result = translate_page_bubbles(cfg.client, llm, template, cfg.glossary, context_window, to_trans, vlm_img.as_ref()) => result,
    }
}
