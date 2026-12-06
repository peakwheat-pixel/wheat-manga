# New Manga v2 — Windows 本机环境与模型下载清单 (`SETUP_WINDOWS.md`)

> 目标硬件：Windows 10/11 x64 + NVIDIA GeForce RTX 5070 Ti（16 GB VRAM）。按阶段装环境，**阶段 1 不需要装 CUDA**，避免一开始卡在环境配置上。

## 1. 阶段 1 前置环境（纯 CPU 秒编 UI 与书架）
1. **Rust 工具链**：安装 [rustup-init.exe](https://rustup.rs/)（默认选 `x86_64-pc-windows-msvc`）。
2. **Node.js**：安装 Node.js 24（或 22.18 及以上的 22 LTS）。前端纯逻辑回归测试 `npm run test:web` 直接运行 TypeScript 源码，依赖其默认开启的类型剥离。
3. **WebView2 Runtime**：Windows 11 已自带；Windows 10 若缺失则安装 Microsoft Edge WebView2 Evergreen。
4. **快速自检**（打开 PowerShell）：
   ```powershell
   rustc --version
   cargo --version
   node --version
   npm --version
   ```
5. **开工命令**：把 `AGENTS.md` 放进空文件夹 `new-manga-v2/`，让 AI 编程工具执行阶段 1 后，用下面两条命令验收：
   ```powershell
   npm run typecheck
   cargo check --manifest-path src-tauri/Cargo.toml
   npm run tauri dev
   ```
6. **每次修改后必须通过**（仓库根目录执行）：
   ```powershell
   cargo check --manifest-path src-tauri/Cargo.toml --all-targets
   cargo test --manifest-path src-tauri/Cargo.toml --lib
   npm run typecheck
   npm run test:web
   ```

## 2. 阶段 2 前置环境（开启 RTX 5070 Ti GPU 推理）
进入阶段 2 再安装以下 4 项，随后使用 `cargo build --features cuda` 编译：
1. **Visual Studio 2022 Build Tools**：勾选工作负荷「使用 C++ 的桌面开发」（提供 MSVC 链接器，供 `ort` 与 `candle` 编译）。
2. **CUDA Toolkit 12.x / 13.x**：RTX 50 系（Blackwell）推荐安装与显卡驱动匹配的 CUDA 13.x（或 12.8+），确保 `nvcc --version` 可运行；若使用 CUDA 12.x，请按本机版本设置环境变量 `CUDARC_CUDA_VERSION=12080` 与 `ORT_CUDA_VERSION=12`（`.cargo/config.toml` 已设 `force = false` 不覆盖外部环境变量）。
3. **cuDNN 9.x（对应 CUDA 版本）**：将 `bin`（或 `bin\x64`）与 `include` / `lib`（供 `candle-core/cudnn` 链接 `cudnn.lib` 与查找 `cudnn_version.h`）加入 `CUDNN_PATH` 与系统 `PATH`。注意：`--features cuda` 为链接期绑定 `cudnn.lib`，运行期启动硬依赖 `PATH` 中的 `cudnn64_9.dll`；若未安装 cuDNN，请使用不带 `--features cuda` 的纯 CPU 模式构建。
4. **本地翻译后端（二选一）**：
   - **推荐 Ollama**：安装后拉取 `Qwen 3.5-9B`（或 `Gemma 4 12B`），软件内填写 `http://127.0.0.1:11434/v1` 即可直连。
   - **或 `llama-server`**（`llama.cpp` 官方 OpenAI 兼容服务端）：适合精细控制显存上下文长度与并行槽位。

## 3. 模型权重下载与存放清单
所有模型下载后直接放进 `%APPDATA%\NewMangaV2\models\` 对应子目录（便携模式放程序同级 `models\`）：

| 环节 | 模型名称 | 推荐来源链接 | 存放目录 | 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **检测（主力）** | `koharu-layout-rfdetr-seg-2xl-1152-onnx` | [Hugging Face (FP32)](https://huggingface.co/ShiniShiho/koharu-layout-rfdetr-seg-2xl-1152-onnx) / [FP16 版](https://huggingface.co/Kiznavierr/koharu-layout-rfdetr-seg-2xl-1152-onnx-fp16) | `models/detector/rfdetr-seg-2xl/` | 带分镜与掩膜，主力默认 |
| **检测（备选）** | `ogkalu RT-DETR-v2` + `CTD` | [ogkalu RT-DETR-v2](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) / [CTD](https://github.com/dmMaze/comic-text-detector) | `models/detector/rtdetr-v2/` | 按需切换对比 |
| **OCR（阶段 2 起跑）** | `hayai-ocr-v2.5-nova-onnx` | [Hugging Face (v2.5 ONNX)](https://huggingface.co/bixii/hayai-ocr-v2.5-nova-onnx) / [Kemolate OCR](https://huggingface.co/azeranex/kemolate-ocr) | `models/ocr/hayai-v2.5-onnx/` | 现成 ONNX，先跑通 Rust 链路 |
| **OCR（最终主力）** | `Hayai OCR v2.7 Supernova` | [Hugging Face (v2.7)](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova) | `models/ocr/hayai-v2.7-onnx/` | 用 `tools/model-bench/export_hayai_v27.py` 导出动态 Batch ONNX（支持 `max_batch_size`，默认 8，向后兼容旧单样本图）并过 16 页黄金对拍后替换 |
| **擦除（方案 B）** | `lama-manga.safetensors` | [mayocream/lama-manga](https://huggingface.co/mayocream/lama-manga/blob/main/lama-manga.safetensors) | `models/inpaint/lama-manga/` | Rust `candle` 原生动态加载，默认全走 LaMa |
| **翻译（外接 API）** | `Qwen 3.5-9B` / `Gemma 4 12B` | [Qwen 3.5 官方博客](https://qwen.ai/blog?id=qwen3.5) | 由外部 Ollama 管理 | 均支持原生多模态 VLM 看图纠错（开启后随翻译请求发送页面缩放预览缩略图；云端预设默认关闭，按需手动开启） |

## 4. 常见排坑速查
- **路径过长报错**：在管理员 PowerShell 开启 Windows 长路径支持（`LongPathsEnabled = 1`）。
- **显存与 Ollama 抢占**：在 Ollama 环境变量中设置 `OLLAMA_MAX_LOADED_MODELS=1`，避免多个大模型同时常驻把 16 GB 显存占满。
- **自定义漫画字体**：无需安装到系统，直接把 `.ttf` / `.otf` 字体拖进 `%APPDATA%\NewMangaV2\fonts\` 即可在工作台下拉列表出现。
- **Windows 安装包运行库随包交付**：构建 NSIS/MSI 安装包时，会通过 `tools/stage_win_crt.mjs`（以及 `src-tauri/build.rs` 兜底）自动从本机 Visual Studio Build Tools 提取 x64 MSVC CRT 运行库暂存至 `src-tauri/gen/win-crt/` 并映射到安装目录根目录（随包交付，未提交入 Git）；同时在非 CUDA 构建时自动清理 `target/release/` 残留的 CUDA/ORT DLL 以防 WiX 误打包。如需指定自定义运行库目录，可设置环境变量 `VC_REDIST_CRT_DIR`。构建 CUDA 安装包时须设置 `NM_CUDA_BUNDLE=1` 再执行 `npx tauri build --features cuda --bundles nsis,msi`（切勿仅运行 `npm run stage:win-cuda`，因为 `beforeBuildCommand` 会先清空暂存目录），脚本将一并随包打包真实实体 `onnxruntime_providers_shared.dll`、`onnxruntime_providers_cuda.dll` 及 CUDA 13 + cuDNN 9 运行时 DLL（可通过 `ORT_CUDA_DLL_DIR`、`CUDA_BIN_DIR`、`CUDNN_BIN_DIR` 覆盖来源），实现目标机免装 CUDA Toolkit/cuDNN 开箱即用。

## 5. 开发期门禁（不随应用分发）
- **双层 PDF 真实阅读器检索门禁**：安装 `pip install pymupdf pypdfium2` 后运行，样本由测试生成并交给 `tools/check_pdf_search.py`，要求 MuPDF 与 PDFium 都能检索出全部文字且 MuPDF 无告警。
  ```powershell
  cargo test --manifest-path src-tauri/Cargo.toml --lib -- --ignored pdf_search_reader_gate
  ```
- **模型对拍套件自测**：
  ```powershell
  python -m unittest discover -s tools/model-bench -p "test_*.py"
  ```
- 两项门禁默认不在 `cargo test` / `npm test` 中运行；发布前需要手动执行并保留输出。
