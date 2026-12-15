# wheat-translator — 极简单进程重构规范（原项目二次审核终稿）

## 1. 技术栈与架构红线

* 桌面框架：Tauri 2 (Rust) + React 19 + TypeScript + Tailwind CSS + shadcn/ui。

* 架构原则：严格单进程。禁止引入 Python Sidecar、PyInstaller、host_bridge 或任何常驻子进程；禁止在主程序内置 GGUF/llama.cpp 推理引擎；禁止复刻旧版跨进程 HMAC 授权或 14 层历史数据库迁移。

* 编译隔离（重要）：`Cargo.toml` 必须将 `cuda` 设为可选 Feature（默认纯 CPU 编译，确保阶段 1 无需 CUDA 环境即可秒编）；阶段 2 装齐 Windows 前置环境（Rustup + Node.js + VS C++ Build Tools + CUDA Toolkit 12.x / 13.x + cuDNN）后使用 `--features cuda` 启用 GPU 推理。

* SQLite 并发防互锁（吸取旧版 [connection.py](https://drive.google.com/file/d/18MOuv1wGpBU6jj0HfU7TdHnjQl2PCbzY/view?usp=drivesdk) TASK-060 教训）：强制开启 `PRAGMA journal_mode=WAL`、`PRAGMA busy_timeout=15000`、`PRAGMA foreign_keys=ON`，并使用独立单写者通道或线程安全连接池（严禁 UI 线程与后台流水线共用裸连接），防止事务互锁导致页面卡死在 `running`。

* 图片传输：严禁通过 JSON / Base64 传输漫画原图或渲染图，统一使用 Tauri 自定义二进制协议 `nm://`。仅允许基于数据库主键的受控路由（`nm://localhost/page/{page_id}/raw`、`nm://localhost/page/{page_id}/clean?v={updated_at}`、`nm://localhost/page/{page_id}/thumb`（页面缩略图，读取或懒生成，`Cache-Control: public, max-age=3600`）、`nm://localhost/book/{book_id}/cover`，以及阶段 3 精修工作台外置字体受控路由 `nm://localhost/font/{filename}`），禁止传递裸磁盘路径；`clean` 缓存缺失时自动回退返回原图，只有请求带 `require_clean=1`（导出光栅化时使用）才不回退，此时底图缺失返回 HTTP 409。该红线仅约束应用内 Rust ↔ WebView 之间的 Tauri IPC 与导出通道；外接 OpenAI 兼容 VLM 接口按协议要求随翻译请求发送缩放后的页面预览缩略图（非原图），属于 §2「支持原生 VLM 看图纠错」的合规特性，不在此列——云端预设默认关闭 `vlm_enabled`，仅用户手动开启时才发送，本地回环预设（如 Ollama）保持开启。

* 数据目录隔离与备份：新版默认数据根目录为 `%APPDATA%\wheat-translator`（升级兼容旧版 `%APPDATA%\NewMangaV2`；支持便携模式同级目录），内含 `library.sqlite`、`backups/`、`cache/clean/`、`models/`、`fonts/`，严禁读写早期 `%APPDATA%\com.newmanga.desktop`；设置页提供轻量整库备份/恢复（SQLite Online Backup API 导出单文件 `.zip`，可选连同 `cache/clean/` 擦除底图缓存一起打包，恢复前自动备份当前库并跑 `PRAGMA integrity_check`）。

* 凭据与字体：所有 API Key 必须通过 Rust `keyring` 存入 Windows 凭据管理器（统一键名 `service = "wheat-translator"`、兼容读取旧键 `"NewMangaV2"`、`account = "provider:{provider_id}"`），严禁明文写入 SQLite 或 JSON；支持读取系统字体 + 外置 `fonts/` 目录自定义 `.ttf/.otf` 漫画字体，不随包分发商业字体。

## 2. 外置模型插件与 7 阶段并行流水线

* 模型外置与插件接口：

  * 所有模型独立存放于外置 `models/{detector,ocr,inpaint,upscale}/<model-id>/`，不打入程序本体。

  * 每个模型目录配 `model.json` 声明架构族、后端类型（`ort` / `candle` / `http_plugin`）、权重文件与 SHA-256；Rust 端定义统一 Trait（`DetectorEngine` / `OcrEngine` / `InpaintEngine` / `UpscaleEngine`），启动自动扫描注册。

* 7 阶段流水线细节：

  * 检测（[pykeio/ort](https://github.com/pykeio/ort) v2 CUDA）：默认 [koharu-layout-rfdetr-seg-2xl-1152-onnx](https://huggingface.co/ShiniShiho/koharu-layout-rfdetr-seg-2xl-1152-onnx)（备选 [ogkalu RT-DETR-v2](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) + [CTD](https://github.com/dmMaze/comic-text-detector)）；长图 h/w > 4.0 自动 1152px 切片 + 128px 重叠 NMS；利用 `panel` 分镜框排序阅读顺序；**统一输出 `in_bubble: bool` 与 `is_sfx: bool`**（`RF-DETR-seg` 中 `text` 框面积 >= 80% 落入 `bubble` 为 `true`，其余 `text` 与全部 `onomatopoeia` 为 `false`；`RT-DETR-v2` 中 `text_bubble` 映射为 `true`、`text_free` 为 `false`）；默认 `sfx_policy = SKIP` 跳过拟声词，设置中可一键开启。

  * OCR（`ort` v2 CUDA）：阶段 2 先用现成 [hayai-ocr-v2.5-nova-onnx](https://huggingface.co/bixii/hayai-ocr-v2.5-nova-onnx)（或 [kemolate-ocr](https://huggingface.co/azeranex/kemolate-ocr)）跑通推理链路，随后导出并切换至 [Hayai OCR v2.7 Supernova](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova) ONNX（日/韩/中/英通吃，带 KV-Cache 与 Batch）。

  * 颜色分析：Rust 原生像素聚类采样每个气泡的原文字色、描边色、底色与字号（单页毫秒级，韩漫彩字必备）。

  * 术语提取与 Prompt 模板：支持整卷汇总 + 人工 10 秒快速确认 + 书籍级术语表/禁翻表；内置 `prompt_templates` 表（默认提供「日漫自然口语」「韩漫现代条漫」「直译校对」3 套模板并支持用户自定义）。

  * 翻译（`reqwest` 异步外接 OpenAI 兼容 API）：预设本地 Ollama / `llama-server`（推荐 [Qwen 3.5-9B](https://qwen.ai/blog?id=qwen3.5) 或 Gemma 4 12B，支持原生 VLM 看图纠错）、纯日漫 `Sakura` 及云端 API；3–5 页滑动窗口上下文。

  * 擦除（`candle` CUDA 原生动态分辨率，绕开 ONNX FFT 坑）：加载 [mayocream/lama-manga](https://huggingface.co/mayocream/lama-manga/blob/main/lama-manga.safetensors)（`lama-manga.safetensors`），设置项 `inpaint.strategy`：

    1. `lama`（**默认**）：默认关闭纯色快填，所有待擦文字统一走 `candle` 原生动态 LaMa，杜绝误遮覆盖在画面上的文字。

    2. `auto`（自动模式）：仅对 `in_bubble == true` 且掩膜外环像素高度均匀低方差的区域使用纯色快填，其余全部走动态 LaMa。

    3. `solid_fill`（可选纯色快填）：用户手动显式开启时启用。

    4. 工作台精修时，单框支持手动触发「强制 LaMa 重擦」或「可选生成式重绘」（如 [Koharu Vision Models](https://koharu.rs/models/vision) 中的按需模型）。

  * 调度、容错与显存协同：OCR 完成后「外接 API 翻译 || Candle LaMa 擦除」并行执行；`ort` 与 `candle` 做好显存池限制与释放，与外部 Ollama 共存 16GB 显存不溢出；`pages` 表通过 `translate_status` 与 `inpaint_status` 独立记录并行两路进度，逐页写入 SQLite 断点保存，支持「一键重新翻译失败页面」（仅补跑未完成分支，擦除已成则不重跑 LaMa）。

## 3. 精修工作台、阅读器与所见即所得导出

* 精修高频能力：

  * 页面级 Undo / Redo（`Ctrl+Z` / `Ctrl+Y`）操作历史栈。

  * 支持合并相邻气泡框、中文避头尾标点智能断行（可一键撤销）以及右键「打开原图所在文件夹」（`RevealSource`）。

  * 内置轻量 `issue_markers` 问题打点表：阅读器与工作台均可按页或坐标 `(x, y)` 钉选待修问题（`open / resolved`），精修时按列表快速跳转消项。

* 阅读器记忆：按书独立保存阅读方向、单双页/条漫模式、书签与滚动进度（`scroll_offset_y`）。

* 所见即所得导出：统一由前端复用工作台排版引擎光栅化出图，支持用户选择 `PNG / JPEG (q=92) / WebP (q=90)` 回传 Rust 打包 ZIP，或封装为带透明文本层的双层可检索 PDF，保证预览与成品 100% 一致。特例：启用超分时图像改由 Rust 侧编码，其中 WebP 是无损编码（`image` crate 的 WebP 编码器只支持无损），不属于 q=90 有损，体积明显更大，导出界面有提示。

## 4. 质量对拍与调优规范（开发期强制）

* 在 `tools/model-bench/` 维护独立对拍套件（绝不打包进发行版），使用 15–20 张固定黄金测试页（黑白日漫密集网点、竖排小字振假名、韩漫彩字条漫、跨人物拟声词）对比原版 PyTorch 与 Rust 端推理输出。

* 必须输出量化指标与并排对比图：检测（框数/IoU）、日/韩 OCR（CER/逐字一致率）、`candle` LaMa 擦除（PSNR/SSIM/边缘放大图）与耗时。

* 调优要求：Rust 侧 Resize 插值与归一化必须与原版预处理逐像素对齐；ONNX FP16 导出须保留输入/输出与 LayerNorm 为 FP32 防溢出。

## 5. 数据安全红线（不可违背）

* ReferencedSource 只读原则：导入本地图片、文件夹、ZIP/CBZ/PDF 时只建立索引与引用，绝不复制、覆盖或删除用户原文件。零散多图导入（`source_type='images'`）使用 `images://<sha256>` 指纹 URI 作为 `books.source_path`，避免同目录分批选图唯一性冲突。

* 双独立锁保护（精细粒度）：拆分 `translation_locked`（译文锁）与 `inpaint_locked`（擦除锁），以及可选 `page_locked`；批量重跑或失败页重试时，翻译阶段跳过 `translation_locked`、擦除阶段跳过 `inpaint_locked`，确保重擦不丢译文、重译不丢修图，严禁静默覆盖人工精修。已有擦除底图时执行重擦，仅局部替换未锁定框膨胀掩膜区域像素，严禁整页覆盖破坏 `inpaint_locked` 修图结果。

* 彻底删除应用内书籍时，永不顺带删除用户磁盘上的原始漫画文件。

## 6. 代码整洁与 AI 协作约束

* 仅保留 4 个一级页面：书架（Bookshelf）、工作台（Workbench）、阅读器（Reader）、设置（Settings）。

* 单个源码文件严格控制在 300 行以内，超出必须按职责拆分组件或模块。

* 每次修改完成后必须执行 `cargo check` 与 `npm run typecheck`，确保零编译错误后再交付。

* 默认打包交付口径：除非用户明确要求「全部成果」或类似全量发布表述，否则打包时**默认仅输出 CUDA 免安装便携版文件夹**（`src-tauri/target/release-dist/wheat-translator_x64_cuda_portable/`，不含版本号，升级时同一目录覆盖程序文件，内含 `wheat-translator.exe`、`portable.flag`、28 个运行库 DLL、`LICENSE` 与便携使用说明），不生成 CPU 包、NSIS/MSI 安装包或压缩包；仅当用户明确要求「全部成果」或「全量打包」时，才按版本号分目录输出（`src-tauri/target/release-dist/v<version>/wheat-translator_<version>_x64_cuda_portable/`）并完整输出 CPU + CUDA 的 NSIS/MSI 安装包、便携包与 `SHA256SUMS.txt`。默认的便携版文件夹由 `npm run build:portable`（`tools/build_portable.mjs`）生成；「全量打包」口径加 `--versioned`：`node tools/build_portable.mjs --versioned`。

## 7. 四阶段执行路线图

* **阶段 1（底座与书架）**：纯 CPU 模式初始化 Tauri 2 + React/Tailwind + shadcn/ui + SQLite（WAL 池、独立 `wheat-translator` 目录、一键整库备份），实现只读导入、`nm://` 读图、`keyring` 凭据与 `models/` 扫描。

* **阶段 2（7 阶段 GPU + 对拍）**：开启 `--features cuda` 接入 `ort`（检测 + `sfx_policy` + 先跑 `Hayai v2.5 ONNX`，后导出替换 `v2.7`）、`candle`（动态 LaMa）、颜色分析、整卷术语表/禁翻表、Prompt 模板、并行「翻译 || 擦除」与对拍调优。

* **阶段 3（精修工作台）**：完成 60fps 缩放画布、气泡拖拽增删与合并框、CSS 竖排/横排 + 中文避头尾智能断行、系统/外置字体、`Ctrl+Z` 撤销栈、译文/擦除双独立锁、`issue_markers` 问题打点、右键定位原图与单框重擦/重译。

* **阶段 4（阅读与导出）**：补齐沉浸阅读器（按书记忆阅读方向、单双页/条漫滚动与 `scroll_offset_y` 进度、顺手打点）、前端统一光栅化导出 `PNG/JPEG/WebP` ZIP 与双层 PDF，以及可选超分与 `http_plugin`。