use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

static ORT_ENV: OnceLock<Environment> = OnceLock::new();
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCudaStatus {
    pub compiled: bool,
    pub ort_ready: bool,
    pub candle_ready: bool,
    pub message: String,
    pub last_error: Option<String>,
}

#[cfg(not(feature = "cuda"))]
fn default_cuda_status() -> RuntimeCudaStatus {
    let compiled = cfg!(feature = "cuda");
    RuntimeCudaStatus {
        compiled,
        ort_ready: compiled,
        candle_ready: compiled,
        message: if compiled {
            "GPU CUDA 已就绪".to_string()
        } else {
            "纯 CPU 底座模式".to_string()
        },
        last_error: None,
    }
}

#[cfg(any(feature = "cuda", test))]
#[derive(Default)]
struct GpuHealth {
    // 每条模型路径保留最近一次加载结果，避免后加载的 decoder 掩盖 vision 回退。
    ort: std::collections::BTreeMap<std::path::PathBuf, Option<String>>,
    candle_error: Option<String>,
}

#[cfg(any(feature = "cuda", test))]
impl GpuHealth {
    fn report(&self, probe: (bool, bool)) -> RuntimeCudaStatus {
        let ort_error = self.ort.values().find_map(Clone::clone);
        let ort_ready = probe.0 && ort_error.is_none();
        let candle_ready = probe.1 && self.candle_error.is_none();
        let message = match (ort_ready, candle_ready) {
            (true, true) => "CUDA 环境可用，未记录模型回退",
            (false, true) => "ORT CUDA 探测或模型加载存在失败记录",
            (true, false) => "Candle CUDA 探测或模型加载存在失败记录",
            (false, false) => "ORT 和 Candle 均存在 CUDA 探测或加载失败记录",
        };
        RuntimeCudaStatus {
            compiled: true, ort_ready, candle_ready, message: message.into(),
            last_error: ort_error.or_else(|| self.candle_error.clone())
                .or_else(|| (!probe.0 || !probe.1).then(|| "CUDA 运行时探测未通过".into())),
        }
    }
}

#[cfg(feature = "cuda")]
fn health() -> std::sync::MutexGuard<'static, GpuHealth> {
    static HEALTH: OnceLock<std::sync::Mutex<GpuHealth>> = OnceLock::new();
    HEALTH.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(feature = "cuda")]
pub fn record_candle_cuda_state(ready: bool, err: Option<String>) {
    health().candle_error = (!ready).then(|| err.unwrap_or_else(|| "Candle CUDA 初始化失败".into()));
}

pub fn probe_runtime_cuda_status() -> RuntimeCudaStatus {
    #[cfg(not(feature = "cuda"))]
    { default_cuda_status() }
    #[cfg(feature = "cuda")]
    {
        use ort::ep::{ExecutionProvider, CUDA};
        static PROBE: OnceLock<(bool, bool)> = OnceLock::new();
        let probe = PROBE.get_or_init(|| (CUDA::is_available().unwrap_or(false), candle_core::Device::new_cuda(0).is_ok()));
        health().report(*probe)
    }
}

#[test]
fn decoder_success_cannot_hide_vision_fallback() {
    let mut status = GpuHealth::default();
    status.ort.insert("vision".into(), Some("fallback".into()));
    status.ort.insert("decoder".into(), None);
    assert!(!status.report((true, true)).ort_ready);
    status.ort.insert("vision".into(), None);
    assert!(status.report((true, true)).ort_ready);
    assert!(!status.report((true, false)).candle_ready);
}

fn shared_env() -> AppResult<&'static Environment> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let env = ort::init()
        .with_name("wheat-translator")
        .build()
        .map_err(|e| AppError::Validation(format!("初始化 ORT Environment 失败: {e}")))?;
    let _ = ORT_ENV.set(env);
    ORT_ENV
        .get()
        .ok_or_else(|| AppError::Validation("获取 ORT Environment 失败".to_string()))
}

/// 构建 ort v2 Session（--features cuda 下显式检测 CUDA EP 注册，失败时记录真实原因后再回退 CPU）
pub fn build_ort_session(model_path: &Path, cuda_mem_limit_bytes: usize) -> AppResult<Session> {
    Ok(build_ort_session_with_cuda_flag(model_path, cuda_mem_limit_bytes)?.0)
}

/// 同 `build_ort_session`，额外返回是否成功绑定了 CUDA EP（供上层按需启用 CUDA IoBinding）
pub fn build_ort_session_with_cuda_flag(model_path: &Path, cuda_mem_limit_bytes: usize) -> AppResult<(Session, bool)> {
    let env = shared_env()?;
    let mut builder = Session::builder(env)
        .map_err(|e| AppError::Validation(format!("初始化 ORT SessionBuilder 失败: {e}")))?
        .with_intra_threads(4)
        .map_err(|e| AppError::Validation(format!("设置 ORT 线程数失败: {e}")))?;

    #[cfg(feature = "cuda")]
    {
        use ort::ep::{ArenaExtendStrategy, CUDA};
        let use_tf32 = std::env::var("WHEAT_ORT_TF32")
            .ok()
            .map(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
            .unwrap_or(false);
        let cuda_ep = CUDA::default()
            .with_memory_limit(cuda_mem_limit_bytes)
            .with_arena_extend_strategy(ArenaExtendStrategy::SameAsRequested)
            .with_tf32(use_tf32)
            .build()
            .error_on_failure();
        match builder.clone().with_execution_providers([cuda_ep]) {
            Ok(mut b) => {
                match b.commit_from_file(model_path) {
                    Ok(sess) => {
                        health().ort.insert(model_path.to_owned(), None);
                        return Ok((sess, true));
                    }
                    Err(e) => {
                        let msg = format!("ORT CUDA Session 创建失败，回退 CPU: {e}");
                        eprintln!("[gpu] {msg}");
                        health().ort.insert(model_path.to_owned(), Some(msg));
                    }
                }
            }
            Err(e) => {
                let msg = format!("ORT CUDA EP 注册失败，回退 CPU: {e}");
                eprintln!("[gpu] {msg}");
                health().ort.insert(model_path.to_owned(), Some(msg));
            }
        }
    }
    #[cfg(not(feature = "cuda"))]
    let _ = cuda_mem_limit_bytes;

    let sess = builder
        .commit_from_file(model_path)
        .map_err(|e| AppError::Validation(format!("加载 ONNX 模型失败 ({}): {e}", model_path.display())))?;
    Ok((sess, false))
}
