use crate::error::AppResult;

/// 内存 RGB 图像缓冲区（供阶段 2 统一推理 Trait 消费）
#[derive(Debug, Clone)]
pub struct ImageBuffer {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// 单通道掩膜缓冲区（0 = 背景，255 = 待擦除）
#[derive(Debug, Clone)]
pub struct MaskBuffer {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// 所有检测插件统一输出结构（严格对齐 MODEL_PLUGIN_SPEC.md）
#[derive(Debug, Clone)]
pub struct DetectedRegion {
    pub bbox: [f32; 4],
    pub polygon: Option<Vec<[f32; 2]>>,
    pub mask_rle: Option<Vec<u8>>,
    pub panel_index: Option<u32>,
    pub in_bubble: bool,
    pub is_sfx: bool,
    pub confidence: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InpaintStrategy {
    Lama,
    Auto,
    SolidFill,
}

pub trait DetectorEngine: Send + Sync {
    fn detect(&self, rgb: &ImageBuffer, lang: &str) -> AppResult<Vec<DetectedRegion>>;

    /// 可选 CPU 预处理（切片与抗锯齿缩放），供预取线程池与 GPU 推理重叠执行
    fn prepare_detect(&self, _rgb: &ImageBuffer) -> Option<Box<dyn std::any::Any + Send>> {
        None
    }

    /// 消费 `prepare_detect` 预构建的输入张量完成检测；默认回退 `detect`
    fn detect_prepared(
        &self,
        rgb: &ImageBuffer,
        lang: &str,
        _prepared: Box<dyn std::any::Any + Send>,
    ) -> AppResult<Vec<DetectedRegion>> {
        self.detect(rgb, lang)
    }

    /// 动态调整文本检测置信度阈值（None 表示沿用模型自身默认值）
    fn set_conf_threshold(&self, _conf: Option<f32>) {}
}

pub trait OcrEngine: Send + Sync {
    fn recognize_batch(&self, crops: &[ImageBuffer], lang: &str) -> AppResult<Vec<String>>;

    /// 逐框返回识别结果，允许上层区分“真为空白”与“单框识别异常”（默认适配 recognize_batch）
    fn recognize_batch_checked(&self, crops: &[ImageBuffer], lang: &str) -> AppResult<Vec<Result<String, String>>> {
        Ok(self.recognize_batch(crops, lang)?.into_iter().map(Ok).collect())
    }

    /// 是否支持跨页合并大批量推理（仅动态 Batch 引擎返回 true，避免破坏单页回退/模拟测试语义）
    fn supports_cross_page_batch(&self) -> bool {
        false
    }
}

pub trait InpaintEngine: Send + Sync {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> AppResult<ImageBuffer>;
}

pub trait UpscaleEngine: Send + Sync {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer>;
}
