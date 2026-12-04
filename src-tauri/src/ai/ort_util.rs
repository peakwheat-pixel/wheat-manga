use std::path::Path;
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::Session;

use crate::error::{AppError, AppResult};

static ORT_ENV: OnceLock<Environment> = OnceLock::new();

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

/// 构建 ort v2 Session（--features cuda 下挂载 CUDA EP 并按调用方指定显存预算限制 BFCArena）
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
            .build();
        if let Ok(b) = builder.clone().with_execution_providers([cuda_ep]) {
            builder = b;
        }
    }
    #[cfg(not(feature = "cuda"))]
    let _ = cuda_mem_limit_bytes;

    builder
        .commit_from_file(model_path)
        .map_err(|e| AppError::Validation(format!("加载 ONNX 模型失败 ({}): {e}", model_path.display())))
}
