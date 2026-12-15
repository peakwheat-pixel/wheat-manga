# wheat-translator — 外置模型插件与对拍规范 (`MODEL_PLUGIN_SPEC.md`)

> 适用范围：阶段 2 接入 `ort`（ONNX CUDA）与 `candle`（SafeTensors CUDA）前先对齐此接口，确保所有模型热插拔、无硬编码、可量化对拍。

## 1. 外置 `models/` 目录结构
默认位于 `%APPDATA%\wheat-translator\models\`（兼容旧版 `NewMangaV2\models\`；便携模式位于程序同级 `data\models\`），启动时由 `src-tauri/src/ai/registry.rs` 自动扫描注册：

```text
models/
├── detector/
│   ├── rfdetr-seg-2xl/        # 主力：koharu-layout-rfdetr-seg-2xl-1152-onnx
│   │   ├── model.json
│   │   └── rfdetr-seg-2xlarge.onnx
│   └── rtdetr-v2/             # 备选：ogkalu RT-DETR-v2 + CTD
├── ocr/
│   ├── hayai-v2.5-onnx/       # 阶段 2 快速起跑现成 ONNX
│   └── hayai-v2.7-onnx/       # 导出并对拍达标后替换的主力
├── inpaint/
│   └── lama-manga/            # 主力（方案 B）：candle 动态加载 lama-manga.safetensors
└── upscale/
    └── realesrgan-x2/         # 可选超分 ONNX
```

## 2. `model.json` 标准元数据格式
每个模型子目录必须包含一个 `model.json`，示例（以 `lama-manga` 与 `rfdetr-seg-2xl` 为例）：

```json
{
  "id": "rfdetr-seg-2xl",
  "name": "Koharu RF-DETR-seg 2XL (1152)",
  "task": "detector",
  "backend": "ort",
  "arch": "rfdetr_seg",
  "languages": ["ja", "ko", "zh", "en"],
  "files": [
    { "role": "weights", "path": "rfdetr-seg-2xlarge.onnx", "sha256": "<optional-verified-hash>" }
  ],
  "input": { "size": 1152, "normalize": "imagenet", "dynamic_tiling_ratio": 4.0, "tile_overlap": 128 },
  "defaults": { "conf_threshold": 0.35, "bubble_contain_ratio": 0.80 }
}
```

```json
{
  "id": "lama-manga",
  "name": "LaMa Manga Dynamic (Candle)",
  "task": "inpaint",
  "backend": "candle",
  "arch": "lama_fourier",
  "files": [
    { "role": "weights", "path": "lama-manga.safetensors", "sha256": "<optional-verified-hash>" }
  ],
  "input": { "pad_multiple": 8, "dynamic_resolution": true },
  "defaults": { "mask_dilate_px": 5 }
}
```

`backend` 仅允许三个枚举值：`ort`（ONNX Runtime CUDA/CPU）、`candle`（Rust Candle SafeTensors CUDA/CPU）、`http_plugin`（可选外部 HTTP 扩展，供 `inpaint` 生成式重绘或 `upscale` 超分按需挂载）。
- **允许的 `(task, backend)` 矩阵**：`detector` 仅支持 `ort`；`ocr` 仅支持 `ort`；`inpaint` 支持 `candle` / `http_plugin`；`upscale` 支持 `ort` / `http_plugin`。
- **`id` 命名规则**：1..64 位 ASCII 字母数字及 `-` / `_` / `.`，严禁包含冒号或路径字符。

## 3. Rust 统一推理 Trait 契约（`src-tauri/src/ai/traits.rs`）

```rust
pub struct DetectedRegion {
    pub bbox: [f32; 4],               // 归一化 [x, y, w, h] (0..1)
    pub polygon: Option<Vec<[f32; 2]>>, // 归一化多边形顶点 (0..1)，持久化入 regions.polygon_json
    pub mask_rle: Option<Vec<u8>>,    // 单页内存流水线直传擦除的像素级掩膜（或由多边形生成）
    pub panel_index: Option<u32>,     // 分镜框编号（用于阅读顺序排序）
    pub in_bubble: bool,              // 统一标志：true=气泡内，false=跨画面/旁白/拟声词
    pub is_sfx: bool,                 // true=拟声词（默认受 sfx_policy=skip 控制）
    pub confidence: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InpaintStrategy {
    Lama,       // 默认：关闭纯色快填，全部走 candle 动态 LaMa
    Auto,       // 自动：仅 in_bubble && 外环像素低方差走纯色快填，其余走 LaMa
    SolidFill,  // 可选：用户手动显式开启
}

pub trait DetectorEngine: Send + Sync {
    fn detect(&self, rgb: &ImageBuffer, lang: &str) -> Result<Vec<DetectedRegion>>;

    /// 动态调整文本检测置信度阈值（None 表示沿用模型自身默认值）
    fn set_conf_threshold(&self, _conf: Option<f32>) {}
}

pub trait OcrEngine: Send + Sync {
    /// 整批识别；单框失败以空字符串占位，供不关心逐框结果的旧调用使用
    fn recognize_batch(&self, crops: &[ImageBuffer], lang: &str) -> Result<Vec<String>>;

    /// 逐框返回识别结果，让上层区分「真为空白」与「单框识别异常」；默认适配 recognize_batch。
    /// 返回空白文本的框由流水线按失败处理：保留原像素并写入 ocr_failed，不得擦除
    fn recognize_batch_checked(&self, crops: &[ImageBuffer], lang: &str) -> Result<Vec<Result<String, String>>> {
        Ok(self.recognize_batch(crops, lang)?.into_iter().map(Ok).collect())
    }
}

pub trait InpaintEngine: Send + Sync {
    fn inpaint(&self, rgb: &ImageBuffer, mask: &MaskBuffer) -> Result<ImageBuffer>;
}

pub trait UpscaleEngine: Send + Sync {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> Result<ImageBuffer>;
}
```

### OCR 引擎：Hayai OCR v2.7（`arch = "hayai_v2_7"`）
- 插件目录含 `vision` / `decoder` / `tokenizer` 三个文件；`input.max_patches`（默认 384）、`input.min_patches`（默认 64）、`defaults.max_new_tokens`（默认 256）与 `defaults.text_rope_offset`（默认 64）可按 `model.json` 覆盖。
- 由 `tools/model-bench/export_hayai_v27.py` 导出的 ONNX 支持动态 Batch（`B` 维，`defaults.max_batch_size` 默认为 8，并向后兼容旧 `B=1` 单样本导出图）：适配器按 `(nh, nw)` 网格成批编码视觉特征，再按 `m_vis` 升序并以精确 `-inf` 注意力掩膜批处理解码，批失败时自动隔离回退单框执行。

### ONNX 超分与 `http_plugin` 扩展协议（阶段 4）
- **ONNX 超分 (`task="upscale", backend="ort"`)**：输入张量 NCHW `[1, 3, H, W]` 值域 `[0, 1]`（FP32）；可选 `input.pad_multiple`（1..64）用于自动边缘复制补边并按实际缩放比例裁回；`defaults.scale` 范围 2..4，分块（512px / 32px 重叠）按首块实际输出倍率分配画布，防止裁切。
- **`http_plugin` 通用协议**（`defaults.endpoint` 为 `http(s)://`，可选 `defaults.timeout_secs` 5..600，凭据存系统 `keyring` 账户 `http_plugin:{task}:{model_id}` 并以 `Authorization: Bearer <token>` 发送，响应体积上限 64MB）：
  - **擦除 (`X-NM-Task: inpaint`, `X-NM-Format: len32-img-mask-png`)**：请求体为 `[4 字节大端序图像 PNG 长度][图像 PNG][灰度掩膜 PNG]`；响应必须返回与请求图像同宽高的 PNG/JPEG/WebP。
  - **超分 (`X-NM-Task: upscale`, `X-NM-Scale: <2..4>`)**：请求体为图像 PNG；响应返回放大后的 PNG/JPEG/WebP。

### `in_bubble` 统一计算规则
- **RF-DETR-seg**：`text` 框面积 >= 80% 落入 `bubble` 掩膜/框内时 `in_bubble = true`；其余 `text` 与全部 `onomatopoeia` 一律 `in_bubble = false`。
- **RT-DETR-v2**：`text_bubble` 映射为 `in_bubble = true`；`text_free` 映射为 `in_bubble = false`。
- **掩膜持久化约定**：`mask_rle` 供单页内存流水线直传擦除以保留最高分割精度，落盘入库统一序列化为 `regions.polygon_json`（无多边形时由 `bbox` 按 `mask_dilate_px` 膨胀生成掩膜）。

### 检测置信度阈值的来源
两个检测器对应用全局阈值的响应不一致，以各自的实现为准：
- **主力 RF-DETR-seg**：每次检测前，流水线都用应用全局设置 `detector.conf_threshold`（设置页「文字检测置信度阈值」，缺省 0.28）调用 `set_conf_threshold`，覆盖 `text` 类的置信度阈值；`model.json` 里的 `defaults.conf_threshold` 对主力模型不生效（读取设置失败时同样回退到 0.28）。其余类别（气泡、分镜框、拟声词）的阈值仍是内置值。
- **备选 RT-DETR-v2**：没有覆写 `set_conf_threshold`，全局设置对它不起作用；它只认自己 `model.json` 里的 `defaults.conf_threshold`（缺省 0.35，与参考实现一致）。备选检测器目前是实验性的，黄金集对拍尚未达标（2026-12-09 最近一次：16 页中 5 页未通过；差距来自模型发布件——HF 仓库的 `detector.onnx` 与 `model.safetensors` 的输出本身不一致，Rust 侧实现与导出件一致，详见 `tools/model-bench/README.md`）。
- 如果要让备选模型也服从全局阈值，需要改代码（让 `RtDetrDetector` 覆写 `set_conf_threshold`）；那会让它偏离参考实现使用的 0.35，与 `tools/model-bench` 的对拍达标冲突，做之前要先解决这一点。

### 局部重擦与 `inpaint_locked` 底图合成规则
- 页面首次批处理擦除生成 `%APPDATA%\wheat-translator\cache\clean\{book_id}\{page_id}.png`（便携模式位于 `data\cache\clean\...`）。
- 当页面已存在 `clean_image_path` 且触发「整页重擦」或工作台「单框强制重擦 / 生成式重绘」时：以现有 `clean_image_path` 为画布基底，**严格跳过所有 `inpaint_locked = 1` 的框**；对目标未锁定框先从原图恢复膨胀掩膜及周边上下文像素，执行局部裁剪（crop + context pad）动态 LaMa 推理后，仅将目标掩膜内像素贴回 `clean_image_path` 并更新 `pages.updated_at`。

## 4. 16GB 显存协同规则（RTX 5070 Ti）
- 视觉推理通过 `EngineHub` 在检测、OCR、LaMa 三个阶段分时互斥加载、用完即释放零常驻：依据开发机 16 GB 显卡观测参考，2.66 MP 长条漫整图 cuDNN LaMa 阶段稳态增量约 **3.5 GB**（瞬时脉冲 ~4.1 GB），可与 Ollama（`Qwen3.5-9B`）平滑共存 16 GB 显存；主力 `RF-DETR-seg 2XL (FP32)` 仅在检测瞬态阶段按 `7.2 GB` BFCArena 上限防止内存碎片，检测结束立即卸载归还显存（仓内未内置自动显存遥测脚本）。
- 显存释放：视觉引擎闲置超过阈值后主动释放 `ort` / `candle` 占用的显存，阈值默认 300 秒（设置项 `vram.idle_auto_release_secs`，可配范围 60–3600 秒，0 表示关闭）。「翻译完成后立即卸载模型」卸载的是本机回环的大模型，由 `vram.auto_unload_llm_on_book_done` 控制，默认关闭。
- 默认 `cargo check` 不启用 CUDA（纯 CPU 占位后端），开启 GPU 时统一使用 `cargo build --features cuda`（通过编译期 `cudnn` 守卫强制启用 `candle-core/cudnn`）。

## 5. 开发期质量对拍规范（`tools/model-bench/`，绝不打包）
- **黄金测试集（15–20 页固定样本）**：覆盖黑白日漫密集网点、竖排小字振假名、韩漫彩字条漫（`h/w > 4`）、跨人物无气泡拟声词 4 类场景。
- **强制验收阈值**（对比原版 PyTorch 输出）：
  - **检测（`ort`）**：同图框数一致率 >= 98%，匹配框平均 IoU >= 0.95。
  - **日/韩 OCR（`ort`）**：相对原版 PyTorch 的字符错误率（CER）差值 <= 0.5%；导出 FP16 时必须保留输入/输出与 LayerNorm 为 FP32。
  - **动态 LaMa 擦除（`candle`）**：相对原版 PyTorch 的 PSNR >= 35 dB、SSIM >= 0.97，并输出掩膜边缘 4x 放大并排对比图供人工肉眼抽查。
- **对齐铁律**：Rust 侧图像 Resize 插值算法（双线性/双三次）与像素归一化公式必须与原版预处理逐像素一致；对拍套件对整页作为一张输入的页逐元素比对两侧的输入张量并计入通过判定（门槛见 `tools/model-bench/README.md`）。
- **独立参考铁律**：检测参考必须由独立 PyTorch 实现生成；ONNX Runtime 自比对、掩膜缺失或为空、尺寸不一致的用例一律判失败，不得降级放行（详见 `tools/model-bench/README.md`）。
