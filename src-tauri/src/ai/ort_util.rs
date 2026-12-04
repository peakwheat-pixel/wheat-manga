use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};

use ort::environment::Environment;
use ort::session::Session;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

static ORT_ENV: OnceLock<Environment> = OnceLock::new();
static RUNTIME_CUDA: OnceLock<RwLock<RuntimeCudaStatus>> = OnceLock::new();
static CUDA_PROBED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCudaStatus {
    pub compiled: bool,
    pub ort_ready: bool,
    pub candle_ready: bool,
    pub message: String,
    pub last_error: Option<String>,
}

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

fn status_lock() -> &'static RwLock<RuntimeCudaStatus> {
    RUNTIME_CUDA.get_or_init(|| RwLock::new(default_cuda_status()))
}

pub fn record_ort_cuda_state(ready: bool, err: Option<String>) {
    CUDA_PROBED.store(true, Ordering::Relaxed);
    let mut g = status_lock().write().unwrap_or_else(|e| e.into_inner());
    g.ort_ready = ready;
    if let Some(e) = err {
        g.last_error = Some(e);
    }
    refresh_cuda_message(&mut g);
}

pub fn record_candle_cuda_state(ready: bool, err: Option<String>) {
    CUDA_PROBED.store(true, Ordering::Relaxed);
    let mut g = status_lock().write().unwrap_or_else(|e| e.into_inner());
    g.candle_ready = ready;
    if let Some(e) = err {
        g.last_error = Some(e);
    }
    refresh_cuda_message(&mut g);
}

fn refresh_cuda_message(st: &mut RuntimeCudaStatus) {
    if !st.compiled {
        st.message = "纯 CPU 底座模式".to_string();
        return;
    }
    if st.ort_ready && st.candle_ready {
        st.message = "GPU CUDA 已就绪（cuDNN 加速）".to_string();
    } else if !st.ort_ready && !st.candle_ready {
        st.message = "CUDA 不可用（已回退 CPU）".to_string();
    } else if !st.ort_ready {
        st.message = "ORT CUDA 不可用（已部分回退 CPU）".to_string();
    } else {
        st.message = "Candle CUDA 不可用（已部分回退 CPU）".to_string();
    }
}

/// 运行时实时探针：仅首次调用执行实际 GPU 探测并缓存，避免重复初始化 CUDA 阻塞主线程
pub fn probe_runtime_cuda_status() -> RuntimeCudaStatus {
    #[cfg(not(feature = "cuda"))]
    {
        default_cuda_status()
    }
    #[cfg(feature = "cuda")]
    {
        if CUDA_PROBED.swap(true, Ordering::AcqRel) {
            return status_lock().read().unwrap_or_else(|e| e.into_inner()).clone();
        }
        use ort::ep::{ExecutionProvider, CUDA};
        let ort_ok = CUDA::is_available().unwrap_or(false);
        let candle_ok = candle_core::Device::new_cuda(0).is_ok();
        let mut g = status_lock().write().unwrap_or_else(|e| e.into_inner());
        g.ort_ready = ort_ok;
        g.candle_ready = candle_ok;
        if (!ort_ok || !candle_ok) && g.last_error.is_none() {
            g.last_error = Some("运行时未检测到可用的 CUDA/cuDNN 驱动或 DLL，已回退 CPU".to_string());
        } else if ort_ok && candle_ok {
            g.last_error = None;
        }
        refresh_cuda_message(&mut g);
        g.clone()
    }
}

fn shared_env() -> AppResult<&'static Environment> {
    if let Some(env) = ORT_ENV.get() {
        return Ok(env);
    }
    let env = ort::init()
        .with_name("NewMangaV2")
        .build()
        .map_err(|e| AppError::Validation(format!("初始化 ORT Environment 失败: {e}")))?;
    let _ = ORT_ENV.set(env);
    ORT_ENV
        .get()
        .ok_or_else(|| AppError::Validation("获取 ORT Environment 失败".to_string()))
}

/// 构建 ort v2 Session（--features cuda 下显式检测 CUDA EP 注册，失败时记录真实原因后再回退 CPU）
pub fn build_ort_session(model_path: &Path, cuda_mem_limit_bytes: usize) -> AppResult<Session> {
    let env = shared_env()?;
    let mut builder = Session::builder(env)
        .map_err(|e| AppError::Validation(format!("初始化 ORT SessionBuilder 失败: {e}")))?
        .with_intra_threads(4)
        .map_err(|e| AppError::Validation(format!("设置 ORT 线程数失败: {e}")))?;

    #[cfg(feature = "cuda")]
    {
        use ort::ep::{ArenaExtendStrategy, CUDA};
        let cuda_ep = CUDA::default()
            .with_memory_limit(cuda_mem_limit_bytes)
            .with_arena_extend_strategy(ArenaExtendStrategy::SameAsRequested)
            .with_tf32(false)
            .build()
            .error_on_failure();
        match builder.clone().with_execution_providers([cuda_ep]) {
            Ok(mut b) => {
                match b.commit_from_file(model_path) {
                    Ok(sess) => {
                        record_ort_cuda_state(true, None);
                        return Ok(sess);
                    }
                    Err(e) => {
                        let msg = format!("ORT CUDA Session 创建失败，回退 CPU: {e}");
                        eprintln!("[gpu] {msg}");
                        record_ort_cuda_state(false, Some(msg));
                    }
                }
            }
            Err(e) => {
                let msg = format!("ORT CUDA EP 注册失败，回退 CPU: {e}");
                eprintln!("[gpu] {msg}");
                record_ort_cuda_state(false, Some(msg));
            }
        }
    }
    #[cfg(not(feature = "cuda"))]
    let _ = cuda_mem_limit_bytes;

    builder
        .commit_from_file(model_path)
        .map_err(|e| AppError::Validation(format!("加载 ONNX 模型失败 ({}): {e}", model_path.display())))
}
