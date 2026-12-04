use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ai::detector_rfdetr::RfDetrDetector;
use crate::ai::detector_rtdetr::RtDetrDetector;
use crate::ai::inpaint_lama::CandleLamaInpainter;
use crate::ai::ocr_hayai::HayaiOcr;
use crate::ai::registry::ModelPluginInfo;
use crate::ai::traits::{DetectorEngine, InpaintEngine, OcrEngine};
use crate::error::{AppError, AppResult};

struct CachedSlot<T: ?Sized> {
    plugin_id: String,
    engine: Arc<T>,
}

/// 线程安全推理引擎缓存与 16GB 显存协同中心（支持 arch 路由、版本优先、激活切换与空闲回收）
pub struct EngineHub {
    detector: Mutex<Option<CachedSlot<dyn DetectorEngine>>>,
    ocr: Mutex<Option<CachedSlot<dyn OcrEngine>>>,
    inpainter: Mutex<Option<CachedSlot<dyn InpaintEngine>>>,
    last_activity: Mutex<Option<Instant>>,
}

impl Default for EngineHub {
    fn default() -> Self {
        Self::new()
    }
}

/// 按可选激活 ID 优先选择插件；否则仅从受支持架构中按 (架构优先级, ID 倒序) 选择最优最新版
pub(crate) fn select_ready_plugin<'a>(
    registry: &'a [ModelPluginInfo],
    task: &str,
    preferred_id: Option<&str>,
    hint: &str,
    rank_fn: impl Fn(&ModelPluginInfo) -> Option<u8>,
) -> AppResult<&'a ModelPluginInfo> {
    if let Some(pid) = preferred_id {
        if let Some(found) = registry.iter().find(|m| m.task == task && m.weights_ready && m.id == pid) {
            return Ok(found);
        }
    }
    let mut ready: Vec<(u8, &ModelPluginInfo)> = registry
        .iter()
        .filter(|m| m.task == task && m.weights_ready)
        .filter_map(|m| rank_fn(m).map(|rk| (rk, m)))
        .collect();
    if ready.is_empty() {
        ready = registry
            .iter()
            .filter(|m| m.task == task && m.weights_ready)
            .map(|m| (u8::MAX, m))
            .collect();
    }
    ready.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.id.cmp(&a.1.id)));
    ready
        .into_iter()
        .next()
        .map(|(_, m)| m)
        .ok_or_else(|| AppError::NotFound(format!("未找到就绪的{hint}模型插件（models/{task}/）")))
}

fn clear_slot<T: ?Sized>(slot: &Mutex<Option<CachedSlot<T>>>) {
    if let Ok(mut g) = slot.lock() {
        *g = None;
    }
}

fn get_or_load_by_id<T: ?Sized>(
    slot: &Mutex<Option<CachedSlot<T>>>,
    plugin_id: &str,
    lock_err: &str,
    loader: impl FnOnce() -> AppResult<Arc<T>>,
) -> AppResult<Arc<T>> {
    let mut guard = slot.lock().map_err(|_| AppError::Channel(lock_err.to_string()))?;
    if let Some(ref cached) = *guard {
        if cached.plugin_id == plugin_id {
            return Ok(cached.engine.clone());
        }
        *guard = None;
    }
    let engine = loader()?;
    *guard = Some(CachedSlot {
        plugin_id: plugin_id.to_string(),
        engine: engine.clone(),
    });
    Ok(engine)
}

impl EngineHub {
    pub fn new() -> Self {
        Self {
            detector: Mutex::new(None),
            ocr: Mutex::new(None),
            inpainter: Mutex::new(None),
            last_activity: Mutex::new(None),
        }
    }

    pub fn touch_activity(&self) {
        if let Ok(mut g) = self.last_activity.lock() {
            *g = Some(Instant::now());
        }
    }

    pub fn get_detector(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn DetectorEngine>> {
        self.get_detector_with_pref(registry, None)
    }

    pub fn get_detector_with_pref(
        &self,
        registry: &[ModelPluginInfo],
        preferred_id: Option<&str>,
    ) -> AppResult<Arc<dyn DetectorEngine>> {
        // 检测器、OCR 与 LaMa 严格分时互斥独占显存，防止多引擎叠加突破 16GB 共存预算
        clear_slot(&self.ocr);
        clear_slot(&self.inpainter);
        self.touch_activity();
        let info = select_ready_plugin(registry, "detector", preferred_id, "检测", |m| match m.arch.as_str() {
            "rfdetr_seg" => Some(0),
            "rtdetr_v2" => Some(1),
            _ => None,
        })?;
        get_or_load_by_id(&self.detector, &info.id, "检测缓存锁异常", || match info.arch.as_str() {
            "rfdetr_seg" => Ok(Arc::new(RfDetrDetector::load_from_plugin(info)?)),
            "rtdetr_v2" => Ok(Arc::new(RtDetrDetector::load_from_plugin(info)?)),
            other => Err(AppError::Validation(format!(
                "暂不支持检测架构 `{other}`（当前内置支持 rfdetr_seg / rtdetr_v2）"
            ))),
        })
    }

    pub fn get_ocr(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn OcrEngine>> {
        self.get_ocr_with_pref(registry, None)
    }

    pub fn get_ocr_with_pref(
        &self,
        registry: &[ModelPluginInfo],
        preferred_id: Option<&str>,
    ) -> AppResult<Arc<dyn OcrEngine>> {
        clear_slot(&self.detector);
        clear_slot(&self.inpainter);
        self.touch_activity();
        let info = select_ready_plugin(registry, "ocr", preferred_id, " OCR ", |m| match m.arch.as_str() {
            "hayai_v2_7" => Some(0),
            a if a.starts_with("hayai") => Some(1),
            _ => None,
        })?;
        get_or_load_by_id(&self.ocr, &info.id, "OCR 缓存锁异常", || match info.arch.as_str() {
            "hayai_v2_7" => Ok(Arc::new(crate::ai::ocr_hayai_v27::HayaiOcrV27::load_from_plugin(info)?)),
            a if a.starts_with("hayai") => Ok(Arc::new(HayaiOcr::load_from_plugin(info)?)),
            other => Err(AppError::Validation(format!("暂不支持 OCR 架构 `{other}`"))),
        })
    }

    pub fn get_inpainter(&self, registry: &[ModelPluginInfo]) -> AppResult<Arc<dyn InpaintEngine>> {
        self.get_inpainter_with_pref(registry, None)
    }

    pub fn get_inpainter_with_pref(
        &self,
        registry: &[ModelPluginInfo],
        preferred_id: Option<&str>,
    ) -> AppResult<Arc<dyn InpaintEngine>> {
        clear_slot(&self.detector);
        clear_slot(&self.ocr);
        self.touch_activity();
        let info = select_ready_plugin(registry, "inpaint", preferred_id, "擦除", |m| {
            (m.backend == "candle" && m.arch.contains("lama")).then_some(0)
        })?;
        get_or_load_by_id(&self.inpainter, &info.id, "LaMa 缓存锁异常", || {
            match (info.backend.as_str(), info.arch.as_str()) {
                ("candle", a) if a.contains("lama") => Ok(Arc::new(CandleLamaInpainter::load_from_plugin(info)?)),
                (b, a) => Err(AppError::Validation(format!("暂不支持擦除后端/架构 `{b}/{a}`"))),
            }
        })
    }

    /// 若空闲超过 max_idle（默认 60 秒）则自动释放视觉模型显存
    pub fn maybe_release_if_idle(&self, max_idle: Duration) -> bool {
        let expired = self
            .last_activity
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|ts| ts.elapsed() >= max_idle);
        if !expired {
            return false;
        }
        let has_loaded = self.detector.lock().ok().is_some_and(|g| g.is_some())
            || self.ocr.lock().ok().is_some_and(|g| g.is_some())
            || self.inpainter.lock().ok().is_some_and(|g| g.is_some());
        if has_loaded {
            self.release_vram();
            return true;
        }
        false
    }

    /// 主动释放全部视觉模型会话与显存缓存（避免与外部 Ollama 抢占 16GB VRAM）
    pub fn release_vram(&self) {
        self.release_detector();
        if let Ok(mut g) = self.ocr.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.inpainter.lock() {
            *g = None;
        }
        if let Ok(mut g) = self.last_activity.lock() {
            *g = None;
        }
    }

    /// 仅释放体积最大的检测 Session（在加载 OCR 或进入翻译/擦除前为显存让路）
    pub fn release_detector(&self) {
        if let Ok(mut g) = self.detector.lock() {
            *g = None;
        }
    }
}
