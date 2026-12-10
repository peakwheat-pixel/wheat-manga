use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ai::detector_rfdetr::RfDetrDetector;
use crate::ai::detector_rtdetr::RtDetrDetector;
use crate::ai::http_plugin::{HttpInpaintPlugin, HttpUpscalePlugin};
use crate::ai::inpaint_lama::CandleLamaInpainter;
use crate::ai::ocr_hayai::HayaiOcr;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{DetectorEngine, InpaintEngine, OcrEngine, UpscaleEngine};
use crate::ai::upscale_ort::OrtUpscaler;
use crate::error::{AppError, AppResult};

struct CachedSlot<T: ?Sized> {
    plugin_id: String,
    engine: Arc<T>,
    #[cfg(test)]
    keep_on_switch: bool,
}

/// 线程安全推理引擎缓存与 16GB 显存协同中心（支持 arch 路由、版本优先、激活切换与空闲回收）。
/// 并发契约：`get_*` 系列方法须在应用级 `pipeline_lock` 下调用，以维持三引擎严格分时互斥零常驻不变量。
pub struct EngineHub {
    detector: Mutex<Option<CachedSlot<dyn DetectorEngine>>>,
    ocr: Mutex<Option<CachedSlot<dyn OcrEngine>>>,
    inpainter: Mutex<Option<CachedSlot<dyn InpaintEngine>>>,
    upscaler: Mutex<Option<CachedSlot<dyn UpscaleEngine>>>,
    last_activity: Mutex<Option<Instant>>,
}

impl Default for EngineHub {
    fn default() -> Self {
        Self::new()
    }
}

fn select_ready_plugin_filtered<'a>(
    registry: &'a [ModelPluginInfo],
    task: &str,
    preferred_id: Option<&str>,
    hint: &str,
    allow_pref: impl Fn(&ModelPluginInfo) -> bool,
    rank_fn: impl Fn(&ModelPluginInfo) -> Option<u8>,
) -> AppResult<&'a ModelPluginInfo> {
    if let Some(pid) = preferred_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = registry.iter().find(|m| m.task == task && m.weights_ready && m.id == pid) {
            if allow_pref(found) {
                return Ok(found);
            }
        } else {
            return Err(AppError::NotFound(format!(
                "指定的{hint}模型 `{pid}` 未找到或权重未就绪（请检查 models/{task}/ 或设置页）"
            )));
        }
    }
    let mut ready: Vec<(u8, &ModelPluginInfo)> = registry
        .iter()
        .filter(|m| m.task == task && m.weights_ready)
        .filter_map(|m| rank_fn(m).map(|rk| (rk, m)))
        .collect();
    ready.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.id.cmp(&a.1.id)));
    ready.into_iter().next().map(|(_, m)| m)
        .ok_or_else(|| AppError::NotFound(format!("未找到默认就绪的{hint}模型插件（models/{task}/）")))
}

pub(crate) fn select_ready_plugin<'a>(
    registry: &'a [ModelPluginInfo],
    task: &str,
    preferred_id: Option<&str>,
    hint: &str,
    rank_fn: impl Fn(&ModelPluginInfo) -> Option<u8>,
) -> AppResult<&'a ModelPluginInfo> {
    select_ready_plugin_filtered(registry, task, preferred_id, hint, |_| true, rank_fn)
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn clear_slot<T: ?Sized>(slot: &Mutex<Option<CachedSlot<T>>>) {
    let mut guard = lock_unpoison(slot);
    #[cfg(test)]
    if guard.as_ref().is_some_and(|s| s.keep_on_switch) {
        return;
    }
    *guard = None;
}

fn get_or_load<T: ?Sized>(
    slot: &Mutex<Option<CachedSlot<T>>>,
    info: &ModelPluginInfo,
    _lock_err: &str,
    loader: impl FnOnce() -> AppResult<Arc<T>>,
) -> AppResult<Arc<T>> {
    let plugin_id = serde_json::to_string(info).map_err(|e| AppError::Validation(e.to_string()))?;
    {
        let mut guard = lock_unpoison(slot);
        if let Some(ref cached) = *guard {
            #[cfg(test)]
            if cached.keep_on_switch && cached.plugin_id == info.id { return Ok(cached.engine.clone()); }
            if cached.plugin_id == plugin_id {
                return Ok(cached.engine.clone());
            }
            *guard = None;
        }
    }
    // 持锁外执行耗时模型加载，避免阻塞 release_vram 等协同清理动作
    let engine = loader()?;
    let mut guard = lock_unpoison(slot);
    *guard = Some(CachedSlot {
        plugin_id,
        engine: engine.clone(),
        #[cfg(test)]
        keep_on_switch: false,
    });
    Ok(engine)
}

impl EngineHub {
    pub fn new() -> Self {
        Self {
            detector: Mutex::new(None),
            ocr: Mutex::new(None),
            inpainter: Mutex::new(None),
            upscaler: Mutex::new(None),
            last_activity: Mutex::new(None),
        }
    }

    pub fn touch_activity(&self) {
        *lock_unpoison(&self.last_activity) = Some(Instant::now());
    }

    fn clear_inpainter_slot(&self) {
        clear_slot(&self.inpainter);
        crate::ai::inpaint_fft_gpu::clear_dft_basis_cache();
        crate::ai::vram_reclaim::trim_cuda_mempool();
    }

    pub fn get_detector(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn DetectorEngine>> {
        self.get_detector_with_pref(registry, None)
    }

    pub fn get_detector_with_pref(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn DetectorEngine>> {
        clear_slot(&self.ocr);
        self.clear_inpainter_slot();
        clear_slot(&self.upscaler);
        self.touch_activity();
        // 默认自动路由仅启用已全项对拍达标的 rfdetr_seg；rtdetr_v2 仅在显式指定 preferred_id 时加载
        let info = select_ready_plugin(registry, "detector", preferred_id, "检测", |m| (m.arch == "rfdetr_seg").then_some(0))?;
        get_or_load(&self.detector, info, "检测缓存锁异常", || match info.arch.as_str() {
            "rfdetr_seg" => Ok(Arc::new(RfDetrDetector::load_from_plugin(info)?)),
            "rtdetr_v2" => Ok(Arc::new(RtDetrDetector::load_from_plugin(info)?)),
            other => Err(AppError::Validation(format!("暂不支持检测架构 `{other}`（当前内置支持 rfdetr_seg / rtdetr_v2）"))),
        })
    }

    pub fn get_ocr(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn OcrEngine>> {
        self.get_ocr_with_pref(registry, None)
    }

    pub fn get_ocr_with_pref(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn OcrEngine>> {
        clear_slot(&self.detector);
        self.clear_inpainter_slot();
        clear_slot(&self.upscaler);
        self.touch_activity();
        let info = select_ready_plugin(registry, "ocr", preferred_id, " OCR ", |m| match m.arch.as_str() {
            "hayai_v2_7" => Some(0),
            a if a.starts_with("hayai") => Some(1),
            _ => None,
        })?;
        get_or_load(&self.ocr, info, "OCR 缓存锁异常", || match info.arch.as_str() {
            "hayai_v2_7" => Ok(Arc::new(crate::ai::ocr_hayai_v27::HayaiOcrV27::load_from_plugin(info)?)),
            a if a.starts_with("hayai") => Ok(Arc::new(HayaiOcr::load_from_plugin(info)?)),
            other => Err(AppError::Validation(format!("暂不支持 OCR 架构 `{other}`"))),
        })
    }

    pub fn get_inpainter(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn InpaintEngine>> {
        self.get_inpainter_with_pref(registry, None)
    }

    pub fn get_inpainter_with_pref(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn InpaintEngine>> {
        let info = select_ready_plugin(registry, "inpaint", preferred_id, "擦除", |m| {
            (m.backend == "candle" && m.arch.contains("lama")).then_some(0)
        })?;
        self.load_inpainter_plugin(info)
    }

    /// 显式选择本地 Candle LaMa（忽略非 Candle 偏好，保证“强制 LaMa”永不误调远端插件）
    pub fn get_local_lama_inpainter(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn InpaintEngine>> {
        let info = select_ready_plugin_filtered(
            registry, "inpaint", preferred_id, "本地 LaMa 擦除",
            |m| m.backend == "candle" && m.arch.contains("lama"),
            |m| (m.backend == "candle" && m.arch.contains("lama")).then_some(0),
        )?;
        self.load_inpainter_plugin(info)
    }

    /// 显式选择远端 HTTP 生成式重绘插件
    pub fn get_http_inpainter(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn InpaintEngine>> {
        let info = select_ready_plugin_filtered(
            registry, "inpaint", preferred_id, "HTTP 重绘",
            |m| m.backend == "http_plugin",
            |m| (m.backend == "http_plugin").then_some(0),
        )?;
        self.load_inpainter_plugin(info)
    }

    fn load_inpainter_plugin(&self, info: &ModelPluginInfo) -> AppResult<Arc<dyn InpaintEngine>> {
        clear_slot(&self.detector);
        clear_slot(&self.ocr);
        clear_slot(&self.upscaler);
        self.touch_activity();
        get_or_load(&self.inpainter, info, "LaMa 缓存锁异常", || {
            match (info.backend.as_str(), info.arch.as_str()) {
                ("candle", a) if a.contains("lama") => Ok(Arc::new(CandleLamaInpainter::load_from_plugin(info)?)),
                ("http_plugin", _) => Ok(Arc::new(HttpInpaintPlugin::from_plugin(info)?)),
                (b, a) => Err(AppError::Validation(format!("暂不支持擦除后端/架构 `{b}/{a}`"))),
            }
        })
    }

    pub fn get_upscaler_with_pref(&self, registry: &[ModelPluginInfo], preferred_id: Option<&str>) -> AppResult<Arc<dyn UpscaleEngine>> {
        clear_slot(&self.detector);
        clear_slot(&self.ocr);
        self.clear_inpainter_slot();
        self.touch_activity();
        let info = select_ready_plugin(registry, "upscale", preferred_id, "超分", |m| match m.backend.as_str() {
            "ort" => Some(0),
            "http_plugin" => Some(1),
            _ => None,
        })?;
        get_or_load(&self.upscaler, info, "超分缓存锁异常", || match info.backend.as_str() {
            "ort" => Ok(Arc::new(OrtUpscaler::load_from_plugin(info)?)),
            "http_plugin" => Ok(Arc::new(HttpUpscalePlugin::from_plugin(info)?)),
            b => Err(AppError::Validation(format!("暂不支持超分后端 `{b}`"))),
        })
    }

    /// 若空闲超过 max_idle 则自动释放视觉模型显存（仅当至少一个引擎槽位已加载时返回 true）
    pub fn release_if_idle(&self, max_idle: Duration) -> bool {
        let expired = lock_unpoison(&self.last_activity).is_some_and(|ts| ts.elapsed() >= max_idle);
        if expired && self.has_loaded_slots() {
            self.release_vram();
            return true;
        }
        false
    }

    /// 主动释放全部视觉模型会话与显存缓存（避免与外部 Ollama 抢占 16GB VRAM）
    pub fn release_vram(&self) {
        *lock_unpoison(&self.detector) = None;
        *lock_unpoison(&self.ocr) = None;
        *lock_unpoison(&self.inpainter) = None;
        *lock_unpoison(&self.upscaler) = None;
        *lock_unpoison(&self.last_activity) = None;
        crate::ai::inpaint_fft_gpu::clear_dft_basis_cache();
        crate::ai::vram_reclaim::trim_cuda_mempool();
    }
    pub fn release_all(&self) { self.release_vram(); }
    pub fn has_loaded_slots(&self) -> bool {
        lock_unpoison(&self.detector).is_some() || lock_unpoison(&self.ocr).is_some()
            || lock_unpoison(&self.inpainter).is_some() || lock_unpoison(&self.upscaler).is_some()
    }
    pub fn residency_snapshot(&self) -> (Option<&'static str>, Option<Instant>) {
        let slot = if lock_unpoison(&self.detector).is_some() { Some("detector") }
        else if lock_unpoison(&self.ocr).is_some() { Some("ocr") }
        else if lock_unpoison(&self.inpainter).is_some() { Some("inpaint") }
        else if lock_unpoison(&self.upscaler).is_some() { Some("upscale") }
        else { None };
        (slot, *lock_unpoison(&self.last_activity))
    }

    /// 仅释放体积最大的检测 Session（在加载 OCR 或进入翻译/擦除前为显存让路）
    pub fn release_detector(&self) { clear_slot(&self.detector); }

    #[cfg(test)]
    pub fn poison_detector_for_test(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { let _g = self.detector.lock().unwrap(); panic!("simulated mutex poison"); }));
    }

    #[cfg(test)]
    pub fn set_last_activity_for_test(&self, ts: Option<Instant>) { *lock_unpoison(&self.last_activity) = ts; }

    #[cfg(test)]
    pub fn seed_mock_engines(
        &self, det_id: Option<&str>, det: Option<Arc<dyn DetectorEngine>>,
        ocr_id: Option<&str>, ocr: Option<Arc<dyn OcrEngine>>,
        inp_id: Option<&str>, inp: Option<Arc<dyn InpaintEngine>>,
    ) {
        *lock_unpoison(&self.detector) = det.map(|engine| CachedSlot { plugin_id: det_id.unwrap_or("mock-det").into(), engine, keep_on_switch: true });
        *lock_unpoison(&self.ocr) = ocr.map(|engine| CachedSlot { plugin_id: ocr_id.unwrap_or("mock-ocr").into(), engine, keep_on_switch: true });
        *lock_unpoison(&self.inpainter) = inp.map(|engine| CachedSlot { plugin_id: inp_id.unwrap_or("mock-inp").into(), engine, keep_on_switch: true });
    }
}
#[cfg(test)] #[path = "engine_cache_tests.rs"] mod cache_tests;
