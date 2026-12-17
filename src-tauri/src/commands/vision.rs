use super::provider_store::update_preference;
use crate::ai::{
    translate::{encode_vlm_preview_jpeg, post_chat_completion},
    translation_mode::{Capability, TranslationMode},
};
use crate::db::models::ProviderConfig;
use crate::error::{AppError, AppResult};
use crate::security::{credentials, endpoint};
use crate::state::AppState;
use std::sync::atomic::Ordering;
use tauri::State;

#[tauri::command]
pub fn translation_preference(
    state: State<'_, AppState>,
    provider_id: String,
    url: String,
    model: String,
    mode: Option<TranslationMode>,
    capability: Option<Capability>,
) -> AppResult<Vec<ProviderConfig>> {
    let _guard = state.try_acquire_lock("翻译设置", "保存翻译方式")?;
    if capability == Some(Capability::Verified) {
        return Err(AppError::Validation("请先测试看图能力".into()));
    }
    update_preference(&state.db, &provider_id, &url, &model, mode, capability)
}

// 撤销无需等待流水线结束。凭据中的授权位优先于库中偏好。
#[tauri::command]
pub fn revoke_images(state: State<'_, AppState>, provider_id: String, url: String) -> AppResult<Vec<ProviderConfig>> {
    let providers = super::settings::list_providers_from_db(&state.db)?;
    if !providers
        .iter()
        .any(|p| p.provider_id == provider_id && p.base_url == url && p.vlm_enabled)
    {
        return Err(AppError::Validation("未找到已授权的端点".into()));
    }
    endpoint::save(&credentials::provider_account(&provider_id), &url, false, None)?;
    state.db.write(move |conn| {
        let mut raw: serde_json::Value = serde_json::from_str(&conn.query_row(
            "SELECT value_json FROM app_settings WHERE key='translation.providers'",
            [],
            |r| r.get::<_, String>(0),
        )?)?;
        for p in raw.as_array_mut().into_iter().flatten() {
            if p["provider_id"] == provider_id
                && p["base_url"]
                    .as_str()
                    .and_then(|s| endpoint::canonical(s).ok())
                    .as_ref()
                    == Some(&url)
            {
                p["vlm_enabled"] = false.into();
            }
        }
        conn.execute(
            "UPDATE app_settings SET value_json=?1,updated_at=?2 WHERE key='translation.providers'",
            rusqlite::params![raw.to_string(), chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    })?;
    super::settings::list_providers_from_db(&state.db)
}

#[tauri::command]
pub fn cancel_vision_test(state: State<'_, AppState>) {
    if let Ok(holder) = state.pipeline_lock_holder.read() {
        if *holder == Some("看图能力测试") {
            state.pipeline_cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn challenge() -> AppResult<(String, String)> {
    let colors = [
        ([235, 10, 10], 'R'),
        ([0, 190, 0], 'G'),
        ([10, 10, 240], 'B'),
        ([250, 235, 0], 'Y'),
    ];
    let random = uuid::Uuid::new_v4();
    let values = &random.as_bytes()[..6];
    let answer = values.iter().map(|v| colors[(v % 4) as usize].1).collect();
    let image = image::RgbImage::from_fn(600, 100, |x, _| {
        if x % 100 < 3 || x % 100 >= 97 {
            image::Rgb([255,255,255])
        } else {
            image::Rgb(colors[(values[x as usize / 100] % 4) as usize].0)
        }
    });
    Ok((encode_vlm_preview_jpeg(&image)?, answer))
}

#[tauri::command]
pub async fn test_vision(
    state: State<'_, AppState>,
    provider_id: String,
    url: String,
    model: String,
) -> AppResult<Vec<ProviderConfig>> {
    run_vision_test(&state, provider_id, url, model).await
}

pub(crate) async fn run_vision_test(
    state: &AppState, provider_id: String, url: String, model: String,
) -> AppResult<Vec<ProviderConfig>> {
    let _guard = state.try_acquire_lock("看图能力测试", "测试看图")?;
    state.pipeline_cancel.store(false, Ordering::Relaxed);
    let cfg = crate::pipeline::region_ops::resolve_endpoint(&state.db, Some(&provider_id), true)?;
    if endpoint::canonical(&cfg.base_url)? != url || cfg.model != model {
        return Err(AppError::Validation("供应商已变化，请刷新后重试".into()));
    }
    let client = endpoint::client_for_url(&url)?;
    let (image, answer) = challenge()?;
    let mut body = serde_json::json!({"model":model,"temperature":0,"messages":[{"role":"user","content":[
        {"type":"text","text":"图片从左到右分成六个等宽色块，相邻颜色可能相同。以 R 红 G 绿 B 蓝 Y 黄表示各块颜色，只返回六个连续字母。"},
        {"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}
    ]}]});
    if cfg.disable_thinking {
        body["max_tokens"] = serde_json::json!(128);
    }
    let cancel = async {
        while !state.pipeline_cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    let request = async {
        crate::ai::llm_autostart::prepare(&state.db, &cfg).await?;
        Box::pin(post_chat_completion(&client, &cfg, &body)).await
    };
    let result = tokio::select! {
        _=cancel=>return Err(AppError::Validation("看图测试已取消".into())),
        res=Box::pin(request)=>res?,
    };
    let cleaned = crate::ai::translate::strip_think_blocks(&result);
    let letters: String = cleaned.chars().filter(|c| !c.is_whitespace() && !matches!(c, ',' | '，' | '-' | '、')).collect();
    if !letters.eq_ignore_ascii_case(&answer) {
        return Err(AppError::Validation("随机色块识别不正确，未通过本次看图测试".into()));
    }
    update_preference(&state.db, &provider_id, &url, &model, None, Some(Capability::Verified))
}
