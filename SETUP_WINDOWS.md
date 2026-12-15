# wheat-translator — Windows 本机环境与模型下载清单 (`SETUP_WINDOWS.md`)

> 目标硬件：Windows 10/11 x64 + NVIDIA GeForce RTX 5070 Ti（16 GB VRAM）。按阶段装环境，**阶段 1 不需要装 CUDA**，避免一开始卡在环境配置上。

## 1. 阶段 1 前置环境（纯 CPU 秒编 UI 与书架）
1. **Rust 工具链**：安装 [rustup-init.exe](https://rustup.rs/)（默认选 `x86_64-pc-windows-msvc`）。
2. **Node.js**：安装 Node.js 24（或 22.18 及以上的 22 LTS）。前端回归测试 `npm run test:web` 分两段：`tools/web-tests/*.test.ts` 是纯逻辑测试，由 `node --test` 直接运行 TypeScript 源码，依赖其默认开启的类型剥离；`tools/web-tests/hooks` 与 `tools/web-tests/ui` 下的 `.test.tsx` 是 hook 与界面行为测试，由 vitest + jsdom 运行，需要先 `npm install`（vitest 5 要求 Node 22.12 及以上或 24）。
3. **WebView2 Runtime**：Windows 11 已自带；Windows 10 若缺失则安装 Microsoft Edge WebView2 Evergreen。
4. **快速自检**（打开 PowerShell）：
   ```powershell
   rustc --version
   cargo --version
   node --version
   npm --version
   ```
5. **开工命令**：把 `AGENTS.md` 放进仓库根目录 `wheat-translator/`，在首次初始化或修改后，用下面三条命令验收：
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
7. **首次构建需要联网下载 ONNX Runtime**：`src-tauri/Cargo.toml` 里 `ort` 启用了 `download-binaries`，它的构建脚本在首次编译时下载预编译的 ONNX Runtime 并静态链接。纯 CPU 构建也一样，不需要 CUDA 环境，但要能访问外网。下载结果缓存在 `%LOCALAPPDATA%\ort.pyke.io\dfbin\`，之后不再联网。离线或受限网络的机器有两种做法：
   - **复制缓存**：把联网机器上的 `%LOCALAPPDATA%\ort.pyke.io\dfbin\` 整个复制到离线机器的同一位置。最省事，要求两台机器用的 `ort` 版本相同。
   - **自备 ONNX Runtime**：设置环境变量 `ORT_LIB_LOCATION` 指向自己准备的 ONNX Runtime 库目录（默认静态链接；再设置 `ORT_PREFER_DYNAMIC_LINK=1` 则改为动态链接，并把 `onnxruntime.dll` 复制到输出目录）。
   - 注意：设置了 `CARGO_NET_OFFLINE=1`、`ORT_SKIP_DOWNLOAD=1` 或 `ORT_OFFLINE=1`（`cargo build --offline` 也会让构建脚本看到 `CARGO_NET_OFFLINE`）而缓存与库目录都没有时，`cargo check` 仍能通过，但链接会失败，报错出现在链接步骤而不是构建脚本里。

## 2. 阶段 2 前置环境（开启 RTX 5070 Ti GPU 推理）
进入阶段 2 再安装以下 4 项，随后使用 `cargo build --features cuda` 编译：
1. **Visual Studio 2022 Build Tools**：勾选工作负荷「使用 C++ 的桌面开发」（提供 MSVC 链接器，供 `ort` 与 `candle` 编译）。
2. **CUDA Toolkit 12.x / 13.x**：RTX 50 系（Blackwell）推荐安装与显卡驱动匹配的 CUDA 13.x（或 12.8+），确保 `nvcc --version` 可运行；若使用 CUDA 12.x，请按本机版本设置环境变量 `CUDARC_CUDA_VERSION=12080` 与 `ORT_CUDA_VERSION=12`（`.cargo/config.toml` 已设 `force = false` 不覆盖外部环境变量）。
3. **cuDNN 9.x（对应 CUDA 版本）**：将 `bin`（或 `bin\x64`）与 `include` / `lib`（供 `candle-core/cudnn` 链接 `cudnn.lib` 与查找 `cudnn_version.h`）加入 `CUDNN_PATH` 与系统 `PATH`。注意：`--features cuda` 为链接期绑定 `cudnn.lib`，运行期启动硬依赖 `PATH` 中的 `cudnn64_9.dll`；若未安装 cuDNN，请使用不带 `--features cuda` 的纯 CPU 模式构建。
4. **本地翻译后端（二选一）**：
   - **推荐 Ollama**：安装后拉取 `Qwen 3.5-9B`（或 `Gemma 4 12B`），软件内填写 `http://127.0.0.1:11434/v1` 即可直连。
   - **或 `llama-server`**（`llama.cpp` 官方 OpenAI 兼容服务端）：适合精细控制显存上下文长度与并行槽位。
   - **按需自动拉起（可选）**：设置 → 翻译供应商里，每个供应商多一个「启动命令」输入框。填了之后，翻译前若该地址没有在监听，软件会执行这条命令把服务拉起来，等端口就绪再发请求；闲置 5 分钟（设置项 `vram.idle_auto_release_secs`，默认 300 秒）后自动卸载模型，下次翻译时再次拉起。
     - 示例：`C:\tools\basalt\basalt.exe serve --model Qwen4-35B-A3B --port 8080`
     - 安装 Ollama 的话可填 `ollama serve`（仅当 Ollama 未作为后台服务常驻时需要）。
     - **只有本机回环地址（`127.0.0.1` / `localhost` / `::1`）才会执行命令**；云端供应商即使填了也会被忽略并记一条日志，避免「在设置里填个 URL」变成任意代码执行。
     - 闲置 5 分钟后只卸载模型、不结束进程（服务还在，只是模型被换出显存，下次加载更快）。想让闲置时连进程一起结束，在设置 → 流水线默认值里勾上「闲置释放时连本机翻译服务进程一起结束」（设置项 `vram.kill_llm_on_idle`，默认关闭）。
     - **关闭软件时会结束由本软件拉起的服务进程**（含它派生的子进程）；你自己手动启动的实例不会被结束，只会被卸载模型。

## 3. 模型权重下载与存放清单
所有模型下载后直接放进 `%APPDATA%\wheat-translator\models\` 对应子目录（便携模式放程序同级 `data\models\`）：

| 环节 | 模型名称 | 推荐来源链接 | 存放目录 | 备注 |
| :--- | :--- | :--- | :--- | :--- |
| **检测（主力）** | `koharu-layout-rfdetr-seg-2xl-1152-onnx` | [Hugging Face (FP32)](https://huggingface.co/ShiniShiho/koharu-layout-rfdetr-seg-2xl-1152-onnx) / [FP16 版](https://huggingface.co/Kiznavierr/koharu-layout-rfdetr-seg-2xl-1152-onnx-fp16) | `models/detector/rfdetr-seg-2xl/` | 带分镜与掩膜，主力默认 |
| **检测（备选，实验性）** | `ogkalu RT-DETR-v2` + `CTD` | [ogkalu RT-DETR-v2](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) / [CTD](https://github.com/dmMaze/comic-text-detector) | `models/detector/rtdetr-v2/` | 实验性：黄金集对拍尚未达标，不建议日常使用；设置里的检测阈值对它不生效 |
| **OCR（阶段 2 起跑）** | `hayai-ocr-v2.5-nova-onnx` | [Hugging Face (v2.5 ONNX)](https://huggingface.co/bixii/hayai-ocr-v2.5-nova-onnx) / [Kemolate OCR](https://huggingface.co/azeranex/kemolate-ocr) | `models/ocr/hayai-v2.5-onnx/` | 现成 ONNX，先跑通 Rust 链路 |
| **OCR（最终主力）** | `Hayai OCR v2.7 Supernova` | [Hugging Face (v2.7)](https://huggingface.co/JustANormalTinkerer/hayai-ocr-v2.7-supernova) | `models/ocr/hayai-v2.7-onnx/` | 用 `tools/model-bench/export_hayai_v27.py` 导出动态 Batch ONNX（支持 `max_batch_size`，默认 8，向后兼容旧单样本图）并过 16 页黄金对拍后替换 |
| **擦除（方案 B）** | `lama-manga.safetensors` | [mayocream/lama-manga](https://huggingface.co/mayocream/lama-manga/blob/main/lama-manga.safetensors) | `models/inpaint/lama-manga/` | Rust `candle` 原生动态加载，默认全走 LaMa |
| **翻译（外接 API）** | `Qwen 3.5-9B` / `Gemma 4 12B` | [Qwen 3.5 官方博客](https://qwen.ai/blog?id=qwen3.5) | 由外部 Ollama 管理 | 均支持原生多模态 VLM 看图纠错（开启后随翻译请求发送页面缩放预览缩略图；云端预设默认关闭，按需手动开启） |

## 4. 常见排坑速查
- **路径过长报错**：在管理员 PowerShell 开启 Windows 长路径支持（`LongPathsEnabled = 1`）。
- **显存与 Ollama 抢占**：在 Ollama 环境变量中设置 `OLLAMA_MAX_LOADED_MODELS=1`，避免多个大模型同时常驻把 16 GB 显存占满。
- **自定义漫画字体**：无需安装到系统，直接把 `.ttf` / `.otf` 字体拖进 `%APPDATA%\wheat-translator\fonts\` 即可在工作台下拉列表出现。
- **默认打包：CUDA 免安装便携版文件夹**：在装好第 2 节 CUDA 环境的机器上运行 `npm run build:portable`（即 `tools/build_portable.mjs`）。脚本设置 `NM_CUDA_BUNDLE=1` 后执行 `tauri build --features cuda --no-bundle`，再把 `wheat-translator.exe`、运行库 DLL、`LICENSE`、`portable.flag` 与使用说明组装到 `src-tauri\target\release-dist\wheat-translator_x64_cuda_portable\`（不带版本号；升级时同一目录覆盖程序文件），不生成安装包与压缩包。需要按版本号各留一份时（「全量打包」口径）运行 `node tools/build_portable.mjs --versioned`，输出到 `src-tauri\target\release-dist\v<version>\wheat-translator_<version>_x64_cuda_portable\`。目标目录已经存在时只覆盖程序文件，里面的 `data\` 等个人数据原样保留。`node tools/build_portable.mjs --dry-run` 只检查并打印将要做的事，不构建也不写文件。
- **「全部成果」口径的安装包与运行库随包交付**：构建 NSIS/MSI 安装包时，会通过 `tools/stage_win_crt.mjs`（以及 `src-tauri/build.rs` 兜底）自动从本机 Visual Studio Build Tools 提取 x64 MSVC CRT 运行库暂存至 `src-tauri/gen/win-crt/` 并映射到安装目录根目录（随包交付，未提交入 Git）；同时在非 CUDA 构建时自动清理 `target/release/` 残留的 CUDA/ORT DLL 以防 WiX 误打包。如需指定自定义运行库目录，可设置环境变量 `VC_REDIST_CRT_DIR`。构建 CUDA 安装包时须设置 `NM_CUDA_BUNDLE=1` 再执行 `npx tauri build --features cuda --bundles nsis,msi`（切勿仅运行 `npm run stage:win-cuda`，因为 `beforeBuildCommand` 会先清空暂存目录），脚本将一并随包打包真实实体 `onnxruntime_providers_shared.dll`、`onnxruntime_providers_cuda.dll` 及 CUDA 13 + cuDNN 9 运行时 DLL（可通过 `ORT_CUDA_DLL_DIR`、`CUDA_BIN_DIR`、`CUDNN_BIN_DIR` 覆盖来源），实现目标机免装 CUDA Toolkit/cuDNN 开箱即用。

## 5. 开发期门禁（不随应用分发）

### CUDA 便携版导出验收

```powershell
npm run test:portable:exports
```

打包完成后在仓库根目录运行。默认测试 `src-tauri/target/release-dist/wheat-translator_x64_cuda_portable/`，测试其他便携目录时加 `-- --package "目录路径"`。在中文 Windows x64 登录会话中运行，需有 WebView2 Runtime 和 Python 3.11 或更新版本。首次运行会下载并校验 WinApp CLI 0.8.0。已有同版本工具时可以加 `-- --winapp "winapp.exe 的路径"`。缺少指定版本的 Python 库时，脚本会在临时虚拟环境中安装。

脚本只复制应用程序、DLL 和便携标记，每次新建两页合成书、独立便携库及独立 Win32 桌面。原生保存框通过 `winapp ui` 的 UI Automation 控件操作，前台键鼠保持可用。整卷 ZIP、PDF、单页 PNG、校对 JSON 和 LabelPlus TXT 各验证保存、取消和目标变更拒绝覆盖，共 15 项。所有用例通过后，`src-tauri/target/portable-export-qa/run-*/acceptance.json` 中记录成品校验、目标哈希和数据库检查。失败时命令返回非零，已完成用例和失败详情保存在本次目录的 `cases.jsonl` 和 `worker.log`。

### 其他开发门禁

- **双层 PDF 真实阅读器检索门禁**：安装 `pip install pymupdf pypdfium2` 后运行，样本由测试生成并交给 `tools/check_pdf_search.py`，要求 MuPDF 与 PDFium 都能检索出全部文字且 MuPDF 无告警。
  ```powershell
  cargo test --manifest-path src-tauri/Cargo.toml --lib -- --ignored pdf_search_reader_gate
  ```
  也可以在 GitHub Actions 的「Windows CI」里手动触发并勾选 `pdf_search_gate`，由 CI 安装这两个阅读器后运行这一个测试。
- **模型对拍套件自测**：
  ```powershell
  python -m unittest discover -s tools/model-bench -p "test_*.py"
  ```
- 两项门禁默认不在 `cargo test` / `npm test` 中运行；发布前需要手动执行（PDF 检索门禁也可以在 CI 里手动触发）并保留输出。
