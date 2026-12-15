use super::translate::{ParsedTranslation, TranslationRequest};
use crate::error::{AppError, AppResult};
use std::collections::HashMap;

impl TranslationRequest<'_> {
    /// 服务明确拒绝上下文时先去掉历史，再最多二分两层。所有子请求保留原编号与必需图片。
    pub async fn round(&self, draft: Option<&HashMap<String, String>>) -> AppResult<ParsedTranslation> {
        let mut parts = vec![(self.bubbles, 0)];
        let mut out = ParsedTranslation::default();
        let mut history = self.context_window;
        while let Some((rows, depth)) = parts.pop() {
            if let Some(d) = draft {
                if !rows.iter().any(|b| d.contains_key(&b.id)) {
                    continue;
                }
            }
            let part = Self {
                bubbles: rows,
                context_window: history,
                ..*self
            };
            match Box::pin(part.send_round(draft)).await {
                // 部分本机接口仅返回笼统 400。只尝试一次去掉前文，保留原图文模式与当前页编号。
                Err(AppError::LocalInput(_)) if !history.is_empty() => {
                    if let Some(err) = crate::pipeline::cancel_scope::check_canceled() { return Err(err); }
                    crate::logging::log_info("translate", "local_input_retry", "本机拒绝输入，去掉历史上下文后重试一次");
                    history = &[];
                    parts.push((rows, depth));
                }
                Err(AppError::ContextLimit) if !history.is_empty() => {
                    history = &[];
                    parts.push((rows, depth));
                }
                Err(AppError::ContextLimit) if rows.len() > 1 && depth < 2 => {
                    let (a, b) = rows.split_at(rows.len() / 2);
                    parts.push((b, depth + 1));
                    parts.push((a, depth + 1));
                }
                Err(error) if out.translations.is_empty() => return Err(error),
                Err(error) => {
                    // 保留已成功的子批，其余编号保持待补译或待校对，不再发出请求。
                    crate::logging::log_info("translate", "partial_batch", "子批未完成，保留已成功编号");
                    if draft.is_some() {
                        out.review_error = Some(error.to_string());
                    }
                    for b in self.bubbles {
                        if !out.translations.contains_key(&b.id) && !out.missing_indices.contains(&b.index) {
                            out.missing_indices.push(b.index);
                        }
                    }
                    break;
                }
                Ok(parsed) => {
                    out.translations.extend(parsed.translations);
                    out.missing_indices.extend(parsed.missing_indices);
                }
            }
        }
        Ok(out)
    }
}
