# wheat-translator

基于 **Tauri 2 (Rust) + React 19 + TypeScript + Tailwind CSS** 构建的 Windows 单进程漫画本地翻译、擦除、精修与阅读桌面工作台。

- 下载：[GitHub Releases](https://github.com/peakwheat-pixel/wheat-manga/releases)。当前源码版本 **v1.0.0**（与 `src-tauri/tauri.conf.json` 的 `version` 一致）；此前已发布的安装包见 [v0.2.0](https://github.com/peakwheat-pixel/wheat-manga/releases/tag/v0.2.0)
- 一级页面结构：书架（Bookshelf）、工作台（Workbench）、阅读器（Reader）、设置（Settings）
- 点击侧栏底部「使用帮助」打开内置离线手册。按 F1 查看当前页面或弹窗的教程，按 Esc 返回。支持搜索功能名、故障现象和错误码，也可直接阅读[网页版](docs/user-guide/index.html)、[Markdown 目录](docs/user-guide/README.md)或 [PDF](docs/user-guide/wheat-translator.pdf)。

---

## 一、核心特性

- **极简单进程架构**：无 Python Sidecar、无常驻子进程，所有模型推理、图像处理、数据库读写与系统调用均在单个原生 Rust/Tauri 进程内完成。
- **7 阶段并行 GPU 流水线**：
  - **检测**：通过 `ort` CUDA 运行 [RF-DETR-seg](https://huggingface.co/ShiniShiho/koharu-layout-rfdetr-seg-2xl-1152-onnx)（主力，支持 `panel` 分镜排序与 `bubble` 内外判定）；备选的 [RT-DETR-v2](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) 目前是**实验性**的，黄金集对拍尚未达标。长图自动切片 + 128px 重叠 NMS；支持默认跳过拟声词（`sfx_policy = SKIP`，可一键开启）。
  - **OCR**：支持 [Hayai OCR v2.7 Supernova](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova) 动态 Batch ONNX（日/韩/中/英通吃）及 [hayai-v2.5-onnx](https://huggingface.co/bixii/hayai-ocr-v2.5-nova-onnx) 起跑模型。
  - **颜色采样**：Rust 原生像素聚类采样气泡原字色、描边色、底色与字号。
  - **术语与 Prompt**：整卷术语提取 + 书籍级术语表/禁翻表 + 内置/自定义 `prompt_templates`。
  - **翻译**：通过 `reqwest` 异步对接 OpenAI 兼容 API（支持本地 Ollama / `llama-server` 与云端 API、双语上下文和按供应商记忆的[四种翻译方式](docs/user-guide/07-run.md)，图文模式须单独授权）。
  - **擦除**：通过 `candle` CUDA 原生动态分辨率加载 [lama-manga.safetensors](https://huggingface.co/mayocream/lama-manga/blob/main/lama-manga.safetensors)，内置 CUDA 可分离 2D DFT 加速；支持 `lama`（默认）/ `auto` / `solid_fill` 策略。
  - **并行调度与断点重试**：OCR 完成后「外接翻译 \|\| LaMa 擦除」并行执行，逐页持久化状态；支持双独立锁（`translation_locked` / `inpaint_locked`），重译不丢修图、重擦不丢译文。
- **精修工作台与阅读器**：
  - 缩放画布、拖拽增删与合并气泡框、横排/竖排 + 中文避头尾智能断行、系统与外置 `.ttf/.otf` 字体、页面级撤销/重做、单框重擦/重译、`issue_markers` 问题打点与右键定位原图（`RevealSource`）。
  - 按书独立保存阅读方向、单双页/条漫模式、书签与滚动进度（`scroll_offset_y`）；工作台与阅读器均可顺手打点。
- **所见即所得导出**：前端复用排版引擎光栅化出图，导出 `PNG / JPEG / WebP` ZIP 或带透明文本层的双层可检索 PDF。启用超分时图像改由 Rust 侧编码，其中 WebP 是无损编码（体积明显更大），导出界面有提示。
  - 成品先写成目标目录里的临时文件（数据目录通常在系统盘，导出目标常在其他盘，跨盘改名会失败），全部写完再一步改名到位。进程被强制结束时，目标目录可能残留 `*.tmp.<随机串>` 文件，可以手动删除；若提示「原文件已备份为 …nmv2-bak-…」，说明替换失败且未能自动改回，请按提示把该备份文件改回原文件名。
- **数据安全与隔离**：
  - 只读引用本地目录、散图、ZIP/CBZ/PDF，绝不覆盖或删除磁盘原始漫画文件。
  - SQLite 强制 `PRAGMA journal_mode=WAL` + 单写者串行写通道，支持一键整库 `.zip` 备份与恢复（带边界校验与 `PRAGMA integrity_check`）。
  - API Key 统一加密存入 Windows 凭据管理器（`keyring`，`service = "wheat-translator"`，兼容读取旧版 `"NewMangaV2"`），绝不明文落库。

---

## 二、下载与快速上手

### 1. 选择版本（Windows x64）

当前源码版本为 **v1.0.0**（与 `src-tauri/tauri.conf.json` 的 `version` 一致）。默认交付物是 **CUDA 免安装便携版文件夹** `wheat-translator_x64_cuda_portable/`（整个文件夹放到任意可写目录即可运行，数据保存在程序同级 `data\`）；NSIS `.exe` 与 MSI `.msi` 安装包只在「全部成果」口径下提供。历史发布见 [v0.2.0 发布页](https://github.com/peakwheat-pixel/wheat-manga/releases/tag/v0.2.0)（附 `SHA256SUMS.txt`）：

| 版本 | 适用场景 | 运行库说明 |
| :--- | :--- | :--- |
| **CUDA 便携版（默认交付）** | 具备 NVIDIA 独显、不想安装 | 文件夹内自带全部运行库 DLL（MSVC CRT + ORT CUDA + CUDA 13 + cuDNN 9），目标机免装 CUDA Toolkit 与 cuDNN；源码打包见第四节 `npm run build:portable` |
| **CUDA 版安装包（推荐）** | 具备 NVIDIA 独显与显卡驱动的 Windows 10/11 | 安装包已内置全部 **28 个运行库 DLL**（MSVC CRT + ORT CUDA + CUDA 13 + cuDNN 9），**目标机免装 CUDA Toolkit 与 cuDNN**，仅需系统具备支持 CUDA 13 的 NVIDIA 驱动 |
| **CPU 版** | 无 NVIDIA 独显 / 仅轻量化校对与导出 | 仅包含 MSVC CRT 基础运行库（安装包约 14–37 MiB），不含 CUDA/cuDNN；属于「全部成果」口径 |

> 系统要求：Windows 10/11 x64，以及 Microsoft Edge WebView2 Runtime（Windows 11 默认自带）。

### 2. 数据目录与便携模式

- **默认安装模式**：数据存放于独立目录 `%APPDATA%\wheat-translator\`（若存在旧版 `%APPDATA%\NewMangaV2\library.sqlite` 则自动沿用，不读写早期 `com.newmanga.desktop`），内部结构为：
  - `library.sqlite`（主数据库）
  - `backups/`（整库备份 ZIP）
  - `cache/clean/`（擦除底图缓存）
  - `cache/thumb/`（页面缩略图缓存）
  - `export-staging/`（导出暂存，成品提交后才出现在目标位置）
  - `models/`（外置模型目录）
  - `fonts/`（外置自定义 `.ttf/.otf` 漫画字体）
  - `logs/`（运行日志）
  - `.instance.lock`（同一数据目录只允许一个实例运行）
  - `.restore-recovery/`（恢复备份进行中的现场标记，存在时拒绝启动）
- **便携模式**：在 `wheat-translator.exe` 同级目录新建空文件 `portable.flag`，应用会自动将上述目录切换为程序同级的 `data/`。

### 3. 准备外置模型与翻译后端

安装包不包含大模型权重。请按 [MODEL_PLUGIN_SPEC.md](MODEL_PLUGIN_SPEC.md) 与 [SETUP_WINDOWS.md](SETUP_WINDOWS.md) 将对应模型及 `model.json` 放入 `models/` 对应子目录：

| 环节 | 模型标识 / 权重 | 存放子目录 | 说明 |
| :--- | :--- | :--- | :--- |
| 检测（主力） | `koharu-layout-rfdetr-seg-2xl-1152-onnx` | `models/detector/rfdetr-seg-2xl/` | 默认检测器，带 `panel` 与 `bubble` 掩膜 |
| 检测（备选，实验性） | `ogkalu RT-DETR-v2` | `models/detector/rtdetr-v2/` | 黄金集对拍尚未达标，不建议日常使用；设置里的检测阈值对它不生效，它只认自己 `model.json` 里的阈值 |
| OCR（主力） | `Hayai OCR v2.7 Supernova`（ONNX） | `models/ocr/hayai-v2.7-onnx/` | 支持动态 Batch，可通过 `tools/model-bench/export_hayai_v27.py` 导出 |
| OCR（起跑） | `hayai-ocr-v2.5-nova-onnx` / `kemolate-ocr` | `models/ocr/hayai-v2.5-onnx/` | 现成 ONNX，可直接运行 |
| 擦除（主力） | `lama-manga.safetensors` | `models/inpaint/lama-manga/` | `candle` 原生动态分辨率加载 |

**翻译后端配置**（设置页 → 翻译提供方）：
- **本地推荐**：安装 Ollama 后拉取 `Qwen 3.5-9B` 或 `Gemma 4 12B`，接口填写 `http://127.0.0.1:11434/v1`（建议配置 `OLLAMA_MAX_LOADED_MODELS=1` 以控制 16 GB 显存占用）。
- **云端兼容 API**：支持任意 OpenAI 兼容 `/v1/chat/completions` 接口；云端预设默认关闭图片授权。确认模型能力并授权后，还需选用图文方式才会发送漫画预览图。

---

## 三、快捷键速查

### 工作台（Workbench）

| 快捷键 | 功能 |
| :--- | :--- |
| `Ctrl+Z` | 页面级撤销（含气泡增删、位置修改、译文与链接快照） |
| `Ctrl+Y` / `Ctrl+Shift+Z` | 页面级重做 |
| `Delete` | 删除当前选中的气泡框（含已锁定气泡时自动拦截提示） |
| `Esc` | 退出当前绘制/打点模式或取消选中 |

### 阅读器（Reader）

| 快捷键 | 功能 |
| :--- | :--- |
| `←` / `→` | 按当前阅读方向（RTL / LTR）翻页（单/双页模式） |
| `PageDown` / `Space` | 下一页（单/双页模式） |
| `PageUp` | 上一页（单/双页模式） |
| `Home` / `End` | 跳转至本书第一页 / 最后一页（单/双页模式） |
| `F` | 切换沉浸全屏浏览 |
| `B` | 为当前页添加或取消书签 |
| `Esc` | 退出问题打点模式或退出沉浸模式 |

---

## 四、从源码构建与验证

前置环境细节参见 [SETUP_WINDOWS.md](SETUP_WINDOWS.md)：
- **CPU 模式**：Rust (`x86_64-pc-windows-msvc`)、Node.js（`22.18+` 或 `24`）、WebView2。
- **CUDA 模式**：额外安装 VS 2022 Build Tools（C++ 桌面开发）、CUDA Toolkit `12.x / 13.x`、cuDNN `9.x`。
- **首次构建需要联网**：`ort` 依赖启用了 `download-binaries`，构建脚本会下载预编译的 ONNX Runtime 并静态链接，纯 CPU 构建也一样。下载结果缓存在 `%LOCALAPPDATA%\ort.pyke.io\dfbin\`，之后不再联网；离线机器可以把联网机器上的这个目录整个复制到同一位置（其他做法见 [SETUP_WINDOWS.md](SETUP_WINDOWS.md)）。

```powershell
# 安装前端依赖
npm ci

# 开发与校验门禁
npm run typecheck
npm run test:web
cargo check --manifest-path src-tauri/Cargo.toml --all-targets
cargo test --manifest-path src-tauri/Cargo.toml --lib

# CUDA 功能检查与单测
cargo check --manifest-path src-tauri/Cargo.toml --features cuda --all-targets
cargo test --manifest-path src-tauri/Cargo.toml --features cuda --lib

# 默认打包：只输出 CUDA 免安装便携版文件夹（需要 CUDA 构建环境）
# 产物：src-tauri\target\release-dist\wheat-translator_x64_cuda_portable\（不带版本号，升级时就地覆盖程序文件）
npm run build:portable

# 全量打包口径：按版本号各留一份
# 产物：src-tauri\target\release-dist\v<version>\wheat-translator_<version>_x64_cuda_portable\
node tools/build_portable.mjs --versioned

# 安装包属于「全部成果」口径，仅在明确需要 NSIS + MSI 时使用
npx tauri build --bundles nsis,msi                            # CPU 版
$env:NM_CUDA_BUNDLE = "1"                                     # CUDA 版：随包带上 CUDA 13 + cuDNN 9 运行库
npx tauri build --features cuda --bundles nsis,msi
```

---

## 五、文档索引

- Windows 环境与模型下载指南：[SETUP_WINDOWS.md](SETUP_WINDOWS.md)
- 外置模型插件接口规范：[MODEL_PLUGIN_SPEC.md](MODEL_PLUGIN_SPEC.md)
- 数据库表结构设计：[DB_SCHEMA.md](DB_SCHEMA.md)
- 架构与开发红线规范：[AGENTS.md](AGENTS.md)
- 模型精度与性能对拍套件：[tools/model-bench/README.md](tools/model-bench/README.md)

---

## 六、开源协议

本项目采用 [GNU General Public License v3.0](LICENSE)（GPL-3.0）开源。
