use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::StatusCode;

use crate::ai::http_plugin::read_bounded_bytes;
use crate::ai::translate::LlmEndpointConfig;
use crate::db::DbManager;
use crate::error::{AppError, AppResult};
use crate::pipeline::region_ops::resolve_endpoint;
use crate::security::credentials::safe_http_error_summary;

/// 解析供应商 `/models` 响应：优先匹配 OpenAI `data[].id`，兼容 Ollama `models[].name` / `models[].id`
pub fn parse_provider_models_json(raw: &str) -> AppResult<Vec<String>> {
    let val: serde_json::Value = serde_json::from_str(raw)
        .map_err(|_| AppError::Validation("模型列表响应不是合法 JSON".to_string()))?;
    let mut ids = BTreeSet::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                ids.insert(id.to_string());
            }
        }
    }
    if ids.is_empty() {
        if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
            for item in arr {
                let candidate = item
                    .get("id")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let Some(id) = candidate {
                    ids.insert(id.to_string());
                }
            }
        }
    }
    Ok(ids.into_iter().collect())
}

async fn load_provider_cfg(db: &Arc<DbManager>, provider_id: &str) -> AppResult<LlmEndpointConfig> {
    let db_r = db.clone();
    let pid = provider_id.to_string();
    let cfg = tokio::task::spawn_blocking(move || resolve_endpoint(&db_r, Some(&pid), true))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
    super::llm_autostart::prepare(db, &cfg).await?;
    Ok(cfg)
}

async fn request_models_raw(cfg: &LlmEndpointConfig) -> AppResult<(StatusCode, String, u128)> {
    let client = crate::security::endpoint::client_for_url(&cfg.base_url)?;
    let url = format!("{}/models", cfg.base_url.trim_end_matches('/'));
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let mut req = client.get(&url).timeout(Duration::from_secs(15));
    if let Some(key) = cfg
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        req = req.bearer_auth(key);
    }
    let started = Instant::now();
    let resp = req.send().await.map_err(|e| {
        AppError::Channel(format!(
            "连接供应商失败: {}",
            crate::security::endpoint::describe_reqwest_error(&e, &cfg.base_url, &secrets)
        ))
    })?;
    let latency = started.elapsed().as_millis();
    let status = resp.status();
    let bytes = read_bounded_bytes(
        resp,
        if status.is_success() {
            4 * 1024 * 1024
        } else {
            8192
        },
    )
    .await?;
    Ok((
        status,
        String::from_utf8_lossy(&bytes).into_owned(),
        latency,
    ))
}

/// 拉取指定供应商的可用模型列表
pub async fn fetch_provider_model_ids(
    db: &Arc<DbManager>,
    provider_id: &str,
) -> AppResult<Vec<String>> {
    let cfg = load_provider_cfg(db, provider_id).await?;
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let (status, text, _) = request_models_raw(&cfg).await?;
    if !status.is_success() {
        return Err(AppError::Validation(safe_http_error_summary(
            "拉取模型列表失败",
            status,
            &text,
            &secrets,
        )));
    }
    parse_provider_models_json(&text)
}

/// 测试指定供应商连接并返回延迟与状态描述
pub async fn probe_provider_connection(
    db: &Arc<DbManager>,
    provider_id: &str,
) -> AppResult<String> {
    let cfg = load_provider_cfg(db, provider_id).await?;
    let secrets: Vec<&str> = cfg.api_key.as_deref().into_iter().collect();
    let (status, text, latency) = request_models_raw(&cfg).await?;
    if status.is_success() {
        let models = parse_provider_models_json(&text).unwrap_or_default();
        let target = cfg.model.trim();
        let matched = !target.is_empty() && models.iter().any(|m| m == target);
        return Ok(if models.is_empty() {
            format!("连接成功（{latency} ms，HTTP {}）", status.as_u16())
        } else if matched {
            format!(
                "连接成功（{latency} ms，已检测到模型 {target}，共 {} 个模型）",
                models.len()
            )
        } else {
            format!(
                "连接成功（{latency} ms，返回 {} 个模型；注意当前配置模型 `{target}` 未在列表中）",
                models.len()
            )
        });
    }
    if matches!(
        status,
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
    ) {
        let client = crate::security::endpoint::client_for_url(&cfg.base_url)?;
        let chat_url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let body = serde_json::json!({
            "model": cfg.model,
            "max_tokens": 1,
            "messages": [{ "role": "user", "content": "ping" }]
        });
        let mut req = client
            .post(&chat_url)
            .timeout(Duration::from_secs(15))
            .json(&body);
        if let Some(key) = cfg
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            req = req.bearer_auth(key);
        }
        let started = Instant::now();
        let resp = req.send().await.map_err(|e| {
            AppError::Channel(format!(
                "连接供应商失败: {}",
                crate::security::endpoint::describe_reqwest_error(&e, &cfg.base_url, &secrets)
            ))
        })?;
        let chat_latency = started.elapsed().as_millis();
        let chat_status = resp.status();
        let bytes = read_bounded_bytes(resp, 8192).await?;
        let body_txt = String::from_utf8_lossy(&bytes);
        if chat_status.is_success() {
            return Ok(format!(
                "连接成功（{chat_latency} ms，/chat/completions 探测通过）"
            ));
        }
        return Err(AppError::Validation(safe_http_error_summary(
            "连接测试失败",
            chat_status,
            &body_txt,
            &secrets,
        )));
    }
    Err(AppError::Validation(safe_http_error_summary(
        "连接测试失败",
        status,
        &text,
        &secrets,
    )))
}

/// 调用者持有流水线锁。退出时取消只读探测，避免 90 秒启动等待超过 60 秒退出期限。
pub(crate) async fn cancellable_probe<T>(
    cancel: &std::sync::atomic::AtomicBool,
    request: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<T> {
    use std::sync::atomic::Ordering;
    cancel.store(false, Ordering::Release);
    let canceled = async {
        while !cancel.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        _ = canceled => Err(AppError::Channel("已取消模型服务探测".into())),
        result = request => result,
    }
}

#[tokio::test]
async fn quit_interrupts_pending_probe_and_next_probe_can_run() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let cancel = AtomicBool::new(true);
    let request = async {
        assert!(!cancel.load(Ordering::Acquire));
        cancel.store(true, Ordering::Release);
        std::future::pending::<AppResult<()>>().await
    };
    let result = tokio::time::timeout(Duration::from_secs(2), cancellable_probe(&cancel, request))
        .await
        .unwrap();
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("已取消模型服务探测"));
    assert!(cancellable_probe(&cancel, async { Ok(()) }).await.is_ok());
}
