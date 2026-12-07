use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::{StatusCode, Url};
use serde_json::{json, Value};

use crate::ai::engine_hub::EngineHub;
use crate::ai::translate::is_local_loopback_endpoint;
use crate::db::{repo_settings, DbManager};

const UNLOAD_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone)]
struct LocalLlmActivity {
    origin: String,
    model: Option<String>,
    last_used: Instant,
}

static LAST_LOCAL_LLMS: Mutex<Vec<LocalLlmActivity>> = Mutex::new(Vec::new());

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnloadOutcome {
    Unloaded,
    NotLoaded,
    Busy,
    Unsupported,
    Failed(String),
}

impl UnloadOutcome {
    pub fn describe(&self) -> String {
        match self {
            Self::Unloaded => "已释放本机视觉显存与内存，并已卸载本地大模型".to_string(),
            Self::NotLoaded => "已释放本机视觉显存与内存（本地大模型当前未加载）".to_string(),
            Self::Busy => "已释放本机视觉显存与内存，但本地大模型正忙，稍后可重试卸载".to_string(),
            Self::Unsupported => "已释放本机视觉显存与内存（该本地服务未提供卸载接口）".to_string(),
            Self::Failed(reason) => format!("已释放本机视觉显存与内存，但卸载本地大模型失败: {reason}"),
        }
    }
}

/// 立即裁剪 CUDA 默认异步显存池，将 Candle 释放后仍被池缓存的显存归还给显卡驱动
pub fn trim_cuda_mempool() {
    #[cfg(feature = "cuda")]
    {
        use candle_core::cuda_backend::cudarc::driver::{result, sys};
        if let Ok(dev) = result::device::get(0) {
            if let Ok(pool) = unsafe { result::device::get_default_mem_pool(dev) } {
                let mut threshold: u64 = 0;
                let _ = unsafe {
                    sys::cuMemPoolSetAttribute(
                        pool,
                        sys::CUmemPool_attribute_enum::CU_MEMPOOL_ATTR_RELEASE_THRESHOLD,
                        (&mut threshold as *mut u64).cast(),
                    )
                };
                let _ = unsafe { result::mem_pool::trim_to(pool, 0) };
            }
        }
    }
}

/// 收缩 SQLite 读写连接页缓存并在 Windows 上紧凑进程堆与工作集
pub fn shrink_host_memory(db: Option<&DbManager>) {
    if let Some(db) = db {
        let _ = db.read(|c| {
            let _ = c.execute_batch("PRAGMA shrink_memory;");
            Ok(())
        });
        let _ = db.write(|c| {
            let _ = c.execute_batch("PRAGMA shrink_memory;");
            Ok(())
        });
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetProcessHeap() -> isize;
            fn HeapCompact(h_heap: isize, dw_flags: u32) -> usize;
            fn GetCurrentProcess() -> isize;
            fn SetProcessWorkingSetSize(h_process: isize, min: usize, max: usize) -> i32;
        }
        unsafe {
            let heap = GetProcessHeap();
            if heap != 0 {
                let _ = HeapCompact(heap, 0);
            }
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}

/// 记录本机回环大模型最近一次调用时间，避免视觉槽位提前释放后闲置自动回收哑火
pub fn record_local_llm_activity(base_url: &str, model: &str) {
    if !is_local_loopback_endpoint(base_url) {
        return;
    }
    let Ok(url) = Url::parse(base_url.trim()) else {
        return;
    };
    let origin = url.origin().ascii_serialization();
    let trimmed_model = model.trim();
    let model_opt = (!trimmed_model.is_empty()).then(|| trimmed_model.to_string());
    let mut guard = LAST_LOCAL_LLMS.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|a| a.origin != origin);
    if guard.len() >= 8 {
        guard.remove(0);
    }
    guard.push(LocalLlmActivity {
        origin,
        model: model_opt,
        last_used: Instant::now(),
    });
}

pub fn take_expired_idle_llms(max_idle: Duration) -> Vec<(String, Option<String>)> {
    let mut guard = LAST_LOCAL_LLMS.lock().unwrap_or_else(|e| e.into_inner());
    let mut expired = Vec::new();
    let mut kept = Vec::new();
    for item in guard.drain(..) {
        if item.last_used.elapsed() >= max_idle {
            expired.push((item.origin, item.model));
        } else {
            kept.push(item);
        }
    }
    *guard = kept;
    expired
}

pub fn clear_local_llm_activity(origin: &str) {
    let clean = origin.trim_end_matches('/');
    LAST_LOCAL_LLMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|a| a.origin.trim_end_matches('/') != clean);
}

pub fn read_auto_unload_on_book_done(db: &DbManager) -> bool {
    let Ok(settings) = repo_settings::get_all_settings(db) else {
        return true;
    };
    settings
        .get("vram.auto_unload_llm_on_book_done")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// 从数据库解析目标（或当前激活）供应商是否为本机回环地址，并返回 (origin, model)
pub fn resolve_loopback_target(db: &DbManager, provider_id: Option<&str>) -> Option<(String, Option<String>)> {
    let settings = repo_settings::get_all_settings(db).ok()?;
    let active_id = provider_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            settings
                .get("translation.active_provider_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "ollama-local".to_string());
    let providers = settings.get("translation.providers").and_then(Value::as_array)?;
    let entry = providers
        .iter()
        .find(|p| p.get("provider_id").and_then(Value::as_str) == Some(active_id.as_str()))?;
    let base_url = entry.get("base_url").and_then(Value::as_str)?;
    if !is_local_loopback_endpoint(base_url) {
        return None;
    }
    let origin = Url::parse(base_url.trim()).ok()?.origin().ascii_serialization();
    let model = entry
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((origin, model))
}

/// 通知本机回环大模型服务卸载模型：优先 POST /v1/unload（Basalt），若 404/405 且已知模型名则回退 Ollama keep_alive=0
pub async fn unload_loopback_llm(origin: &str, model: Option<&str>) -> UnloadOutcome {
    let client = match crate::security::endpoint::client() {
        Ok(c) => c,
        Err(e) => return UnloadOutcome::Failed(e.to_string()),
    };
    let clean_origin = origin.trim_end_matches('/');
    let url = format!("{clean_origin}/v1/unload");
    let resp = match client
        .post(&url)
        .timeout(Duration::from_secs(UNLOAD_TIMEOUT_SECS))
        .json(&json!({}))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = e.without_url().to_string();
            crate::logging::log_error("vram_reclaim", "unload_loopback", &msg, json!({ "origin": clean_origin }));
            return UnloadOutcome::Failed(msg);
        }
    };
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status.is_success() {
        clear_local_llm_activity(clean_origin);
        let state_str = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("status").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        crate::logging::log_info(
            "vram_reclaim",
            "unload_loopback",
            &format!("已调用 {url}，返回状态: {}", if state_str.is_empty() { "unloaded" } else { &state_str }),
        );
        return if state_str == "not loaded" {
            UnloadOutcome::NotLoaded
        } else {
            UnloadOutcome::Unloaded
        };
    }
    if status == StatusCode::CONFLICT {
        crate::logging::log_info("vram_reclaim", "unload_loopback", &format!("{url} 返回 409 模型正忙"));
        return UnloadOutcome::Busy;
    }
    if matches!(status, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
        if let Some(m) = model.map(str::trim).filter(|s| !s.is_empty()) {
            let ollama_url = format!("{clean_origin}/api/generate");
            if let Ok(r2) = client
                .post(&ollama_url)
                .timeout(Duration::from_secs(UNLOAD_TIMEOUT_SECS))
                .json(&json!({ "model": m, "keep_alive": 0 }))
                .send()
                .await
            {
                if r2.status().is_success() {
                    clear_local_llm_activity(clean_origin);
                    crate::logging::log_info("vram_reclaim", "unload_ollama", &format!("已通过 {ollama_url} (keep_alive=0) 卸载 {m}"));
                    return UnloadOutcome::Unloaded;
                }
            }
        }
        return UnloadOutcome::Unsupported;
    }
    let err_msg = format!("HTTP {}: {}", status.as_u16(), body.trim());
    crate::logging::log_error("vram_reclaim", "unload_loopback", &err_msg, json!({ "origin": clean_origin }));
    UnloadOutcome::Failed(err_msg)
}

/// 整卷流水线结束统一收尾：释放本机视觉槽位/显存池、收缩内存，并在启用开关且执行过翻译时卸载本地回环 LLM
pub async fn finalize_book_resources(
    db: &Arc<DbManager>,
    hub: &Arc<EngineHub>,
    provider_id: Option<&str>,
    resolved_loopback: Option<(String, Option<String>)>,
    ran_translation: bool,
) {
    hub.release_all();
    let (db_c, pid_c) = (db.clone(), provider_id.map(str::to_string));
    let target_opt = tokio::task::spawn_blocking(move || {
        shrink_host_memory(Some(&db_c));
        if !ran_translation || !read_auto_unload_on_book_done(&db_c) {
            return None;
        }
        resolved_loopback.or_else(|| resolve_loopback_target(&db_c, pid_c.as_deref()))
    })
    .await
    .ok()
    .flatten();
    if let Some((origin, model)) = target_opt {
        let _ = unload_loopback_llm(&origin, model.as_deref()).await;
    }
}

#[cfg(test)]
pub(crate) fn set_local_llm_activity_for_test(origin: &str, model: Option<&str>, last_used: Instant) {
    let mut guard = LAST_LOCAL_LLMS.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|a| a.origin != origin);
    guard.push(LocalLlmActivity {
        origin: origin.to_string(),
        model: model.map(str::to_string),
        last_used,
    });
}
