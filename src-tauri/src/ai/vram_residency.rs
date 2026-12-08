use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::Url;

use crate::ai::engine_hub::EngineHub;
use crate::ai::idle_reaper::read_idle_release_secs;
use crate::ai::translate::is_local_loopback_endpoint;
use crate::ai::vram_reclaim::{
    resolve_loopback_target, shrink_host_memory, unload_loopback_llm_with_timeout,
};
use crate::db::models_pipeline::VramResidencyStatus;
use crate::db::DbManager;

#[derive(Debug, Clone)]
struct LocalLlmActivity {
    origin: String,
    model: Option<String>,
    last_used: Instant,
}

static LAST_LOCAL_LLMS: Mutex<Vec<LocalLlmActivity>> = Mutex::new(Vec::new());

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

pub(crate) fn take_all_active_local_llms() -> Vec<(String, Option<String>)> {
    let mut guard = LAST_LOCAL_LLMS.lock().unwrap_or_else(|e| e.into_inner());
    guard.drain(..).map(|a| (a.origin, a.model)).collect()
}

/// 查询当前视觉引擎槽位与本地大模型驻留情况及距自动回收的剩余秒数
pub fn get_vram_residency_status(db: &DbManager, hub: &EngineHub) -> VramResidencyStatus {
    let idle_release_secs = read_idle_release_secs(db);
    let (slot, visual_last) = hub.residency_snapshot();
    let llms: Vec<(String, Instant)> = {
        let guard = LAST_LOCAL_LLMS.lock().unwrap_or_else(|e| e.into_inner());
        guard.iter().map(|a| (a.origin.clone(), a.last_used)).collect()
    };

    let mut latest: Option<Instant> = visual_last;
    for (_, ts) in &llms {
        latest = Some(match latest {
            Some(cur) if cur > *ts => cur,
            _ => *ts,
        });
    }
    let remaining_secs = if idle_release_secs > 0 {
        latest.map(|ts| idle_release_secs.saturating_sub(ts.elapsed().as_secs()))
    } else {
        None
    };

    VramResidencyStatus {
        visual_loaded: slot.is_some(),
        active_visual_slot: slot.map(str::to_string),
        local_llm_origins: llms.into_iter().map(|(o, _)| o).collect(),
        idle_release_secs,
        remaining_secs,
    }
}

/// 软件窗口关闭 / 应用退出时同步执行：释放本机视觉显存并以短超时通知活跃的本机回环大模型卸载
pub async fn unload_all_on_app_exit(db: &Arc<DbManager>, hub: &Arc<EngineHub>) {
    hub.release_all();
    let mut targets = take_all_active_local_llms();
    let db_c = db.clone();
    let fallback = tokio::task::spawn_blocking(move || {
        shrink_host_memory(Some(&db_c));
        resolve_loopback_target(&db_c, None)
    })
    .await
    .ok()
    .flatten();
    let mut seen: HashSet<String> = targets.iter().map(|(o, _)| o.clone()).collect();
    if let Some((ori, model)) = fallback {
        if seen.insert(ori.clone()) {
            targets.push((ori, model));
        }
    }
    for (origin, model) in targets {
        let _ = unload_loopback_llm_with_timeout(&origin, model.as_deref(), 3).await;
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
