# New Manga v2 全量代码审核报告

- 审核日期：2026-12-08
- 审核对象：`G:\AI\WHEAT-Manga` **工作区当前状态**（分支 `main`，HEAD `b792559`，叠加 98 项未提交改动），不是 HEAD 快照
- 审核方式：只读审核，未修改任何源码、配置或文档；本文件是本次审核的唯一交付物
- 规范优先级：`AGENTS.md` → `DB_SCHEMA.md` → `MODEL_PLUGIN_SPEC.md` → `README.md` / `SETUP_WINDOWS.md` / `tools/model-bench/README.md`
- 级别：**P0 阻断**（损坏或丢失用户数据、静默覆盖人工精修、凭据泄露、死锁卡死）· **P1 严重**（违反红线但不立即毁数据、可复现功能错误、可利用安全问题）· **P2 一般**（边界缺陷、竞态、资源泄漏、错误处理缺失、文档与代码不一致）· **P3 建议**
- 确信度：**已确认**（调用路径已完整追踪或逻辑上可严格推出）· **高**（证据明确，但存在未读的间接调用方或未做运行期验证）· **待验证**（需要特定环境确认，问题单内给出验证步骤）

## 1. 概览

### 1.1 基线门禁

| # | 门禁 | 命令 | 结果 |
|---|---|---|---|
| 1 | 前端类型检查 | `npm run typecheck` | 通过（exit 0） |
| 2 | 前端单元测试 | `npm run test:web` | 通过（32 / 32） |
| 3 | Rust 编译检查（CPU） | `cargo check --manifest-path src-tauri/Cargo.toml --all-targets` | 通过（0 warning / 0 error） |
| 4 | Rust 单元测试（CPU） | `cargo test --manifest-path src-tauri/Cargo.toml --lib` | 152 个：150 passed / 0 failed / 2 ignored |
| 5 | 对拍套件单测 | `python -m unittest discover -s tools/model-bench -p "test_*.py"` | 通过（Ran 5, OK；运行前后 `tools/model-bench` 文件指纹一致） |
| 6 | Rust 编译检查（CUDA） | `cargo check --manifest-path src-tauri/Cargo.toml --features cuda --all-targets` | 通过（0 warning / 0 error；本机 CUDA 13.5） |

基线失败项：**无**。

测试隔离确认（运行 `cargo test` 前已核实）：测试夹具 `TempDirGuard`（`src-tauri/src/tests.rs:14-63`）建立在 `std::env::temp_dir()` 下的 UUID 目录并在 `Drop` 中清理；各测试经 `AppPaths::from_root` 把数据根指向临时目录；唯一使用真实数据目录的 `test_real_gpu_models_smoke` 已 `#[ignore]`，本次未运行 `--ignored`。两处例外见 NM-090（只读探测真实凭据管理器）。

### 1.2 数量统计

| 级别 | 数量 | 已确认 | 高 | 待验证 |
|---|---|---|---|---|
| P0 | 1 | 1 | 0 | 0 |
| P1 | 3 | 3 | 0 | 0 |
| P2 | 19 | 15 | 4 | 0 |
| P3 | 76 | 65 | 7 | 4 |
| 合计 | 99 | 84 | 11 | 4 |

被忽略的 2 个测试：`tests_phase2.rs:169`（裸 `#[ignore]`，真机 GPU 冒烟）与 `tests_final_audit_r6_text.rs:188`（`#[ignore = "需要开发环境安装 pymupdf 和 pypdfium2"]`），相关缺口见 NM-085。

### 1.3 一句话判断

项目整体质量较高，六项门禁全绿，架构红线（单进程、`cuda` 可选 feature、`nm://` 二进制通道、keyring 凭据、数据目录隔离、ReferencedSource 只读、SQLite 连接规范）在实现层面全部成立；但 **§5 双独立锁存在一处实质性破口**——还原笔刷可以无提示地覆盖已擦除锁定的修图底图且无法撤销（P0），另有 3 条 P1 与 19 条 P2 集中在「流水线强制覆盖手动样式」「取消粒度」「导出会话泄漏」「资源上限缺失」和「文档与代码漂移」，其余 76 条为健壮性、测试缺口与一致性建议。

### 1.4 工作区完整性自检

审核全程未执行任何改动工作区或 Git 状态的命令。收尾时重新计算的工作区指纹与开工时一致，详见 6.3。

## 2. 问题索引表

按级别 → 模块排序。「位置」为证据首行所在位置，完整路径与证据见第 3 节。

| ID | 级别 | 确信度 | 模块 | 位置 | 一句话 |
|---|---|---|---|---|---|
| NM-001 | P0 | 已确认 | pipeline / 笔刷 | src-tauri/src/pipeline/brush_ops.rs:114 | 还原笔刷不构建、不扣除 `inpaint_locked` 保护掩膜，涂过锁定框即用原图覆盖人工修图底图，且该页撤销栈被清空 |
| NM-002 | P1 | 已确认 | ai / 检测 | src-tauri/src/ai/detector_bbox.rs:10 | `f32::clamp` 下界可大于上界，贴边或含 NaN 的检测框使 `expand_region_bbox` panic，该页检测每次重试必失败 |
| NM-003 | P1 | 已确认 | db / 章节 | src-tauri/src/db/repo_chapters.rs:252 | `delete_chapter` 删除章节底图缓存前未做来源引用核对，违反 DB_SCHEMA.md §3 |
| NM-004 | P1 | 已确认 | 前端 / 书架 | src/components/bookshelf/BookDetailModal.tsx:126 | 删除章节无确认步骤，「移除章节」文案弱化了级联销毁该章译文、排版样式与全部锁的后果 |
| NM-005 | P2 | 已确认 | pipeline / 排版 | src-tauri/src/pipeline/retypeset.rs:122 | 流水线末尾的自动排版硬编码 `override_manual = true`，覆盖未加锁的手动样式 |
| NM-006 | P2 | 已确认 | pipeline / 编排 | src-tauri/src/pipeline/orchestrator.rs:179 | 取消流水线只在页间生效，不能中止页内阶段与进行中的 LLM 请求（单次最长 600 秒） |
| NM-007 | P2 | 已确认 | db / 仓储 | src-tauri/src/db/repo_regions.rs:167 | OCR 写回把颜色分析得到的字号绑定却未在 SQL 中引用，字号永不落库 |
| NM-008 | P2 | 已确认 | ai / 检测阈值 | src-tauri/src/pipeline/region_ops.rs:103 | 全局检测阈值恒为 0.28：主力模型 `model.json` 的阈值被覆盖，备用模型则完全不受全局阈值影响 |
| NM-009 | P2 | 高 | db / 连接池 | src-tauri/src/db/pool.rs:128 | 单写者线程任一写闭包 panic 即退出，此后全部写入失败直至重启 |
| NM-010 | P2 | 已确认 | ai / 超分 | src-tauri/src/ai/upscale_ort.rs:195 | 超分输出画布无像素上限，128MP 输入 × 4 倍约需 8GB 累加缓冲 |
| NM-011 | P2 | 已确认 | ai / 超分 | src-tauri/src/ai/upscale_ort.rs:264 | `defaults.scale` 被 `let _ =` 丢弃，倍率一致性校验永不生效 |
| NM-012 | P2 | 已确认 | ai / 显存 | src-tauri/src/ai/idle_reaper.rs:12 | 空闲释放默认 300 秒，MODEL_PLUGIN_SPEC.md §4 写「超过 60 秒」 |
| NM-013 | P2 | 已确认 | media / 导入 | src-tauri/src/media/importer.rs:147 | ZIP 条目名未置 UTF-8 标志时按 CP437 解码，日文文件名乱码入库并导致页序错乱 |
| NM-014 | P2 | 已确认 | media / PDF | src-tauri/src/media/pdf_raster.rs:200 | PDF 整档加载与内容流解压均无大小上限，缺少图片通道已有的资源闸门 |
| NM-015 | P2 | 高 | export / 会话 | src-tauri/src/export/session.rs:43 | 导出会话无超时回收，弹窗被卸载后 `ExportLease` 永久占用全局 `pipeline_lock` 直至重启 |
| NM-016 | P2 | 已确认 | 前端 / 工作台 | src/components/workbench/useWorkbenchState.ts:249 | 笔刷、单框重擦 / OCR / 重译、批量排版之后清空撤销历史，无法 `Ctrl+Z` |
| NM-017 | P2 | 高 | 前端 / 工作台 | src/components/workbench/useInspectorDraft.ts:159 | 译文输入框的 IME 组合中间态经 400ms 防抖落库并置 `manual_edited = 1` |
| NM-018 | P2 | 高 | 前端 / 阅读器 | src/components/reader/useReaderState.ts:102 | 阅读状态整份快照并发直发、无序号，乱序完成时进度回退 |
| NM-019 | P2 | 已确认 | 前端 / 设置页 | src/components/settings/PromptTemplatesSection.tsx:34 | 模板与 http_plugin 凭据保存失败后仍清空表单与凭据输入 |
| NM-020 | P2 | 已确认 | CI | .github/workflows/ci.yml:46 | 300 行守卫用 `Measure-Object -Line` 计行，不统计空行，可被空行绕过 |
| NM-021 | P2 | 已确认 | 文档 / 构建 | AGENTS.md:89 | 默认打包口径（仅 CUDA 便携版）无可复现脚本，README 与 SETUP_WINDOWS 仍写 NSIS / MSI |
| NM-022 | P2 | 已确认 | 文档 / DB_SCHEMA | src-tauri/src/db/schema.rs:11 | `DB_SCHEMA.md` 的 v1 DDL 与 `schema.rs` 漂移：`chapters` 等表、`collection` / `quick` 类型、`interrupted` 阶段均未记载 |
| NM-023 | P2 | 已确认 | tools / 对拍 | tools/model-bench/output_rtdetr:— | 备选检测器 RT-DETR-v2 本机对拍报告 `all_passed: false`，文档却将其列为可切换备选 |
| NM-024 | P3 | 已确认 | ai / 检测 | src-tauri/src/ai/detector_post.rs:49 | `overlap_ratio_in_bubble` 与 `mask_to_polygon` 仅被测试引用，生产代码无调用方 |
| NM-025 | P3 | 已确认 | ai / 检测 | src-tauri/src/ai/detector_rfdetr.rs:126 | 模型输出张量的 shape 未校验即按下标读取 |
| NM-026 | P3 | 已确认 | ai / 检测 | src-tauri/src/ai/detector_rtdetr.rs:59 | RT-DETR `input_size`、两检测器 `tile_overlap`、v2.5 `max_new_tokens` 无上下限校验 |
| NM-027 | P3 | 已确认 | ai / 术语 | src-tauri/src/ai/glossary.rs:125 | 术语提取结果回填时 `let _ =` 丢弃写入错误 |
| NM-028 | P3 | 已确认 | ai / 术语 | src-tauri/src/ai/glossary.rs:40 | 术语采样只限行数（240 行），无总字符上限 |
| NM-029 | P3 | 已确认 | ai / 翻译 | src-tauri/src/ai/translate.rs:215 | 仅连接类错误重试一次，429 / 5xx 无退避重试 |
| NM-030 | P3 | 已确认 | ai / 翻译 | src-tauri/src/ai/translate_parse.rs:17 | 响应里的 JSON 数字 / 布尔被转成字符串写入译文 |
| NM-031 | P3 | 已确认 | ai / 日志 | src-tauri/src/ai/translate_parse.rs:177 | 解析失败时把 LLM 响应前 2000 字符（含漫画原文与译文）写入 `errors.jsonl` |
| NM-032 | P3 | 已确认 | pipeline / 编排 | src-tauri/src/pipeline/orchestrator.rs:254 | 整卷模式在页循环结束后才提取术语，术语未参与本轮翻译 |
| NM-033 | P3 | 已确认 | pipeline / 编排 | src-tauri/src/pipeline/staggered.rs:128 | `is_translate_resume` 不识别「译完成、擦失败」页 |
| NM-034 | P3 | 已确认 | pipeline / 页面阶段 | src-tauri/src/pipeline/page_stages.rs:64 | `fail_stage` 丢弃失败状态落盘的结果 |
| NM-099 | P3 | 已确认 | pipeline / 笔刷 | src-tauri/src/pipeline/brush_ops.rs:170 | 笔刷提交先覆盖底图文件，再在事务里检查整页锁，检查失败时文件已被改写 |
| NM-035 | P3 | 已确认 | ai / 擦除 | src-tauri/src/ai/inpaint_tiling.rs:94 | 分块路径未校验 mask 与 rgb 尺寸一致（当前调用方成对构造，不可达） |
| NM-036 | P3 | 已确认 | ai / 显存 | src-tauri/src/ai/idle_reaper.rs:47 | `probe_loopback_unload` 全库无调用方 |
| NM-037 | P3 | 已确认 | db / 仓储 | src-tauri/src/db/repo_books.rs:281 | 三处缓存删除 `let _ =` 吞错；删章节与流水线擦除并发时留下孤儿底图 |
| NM-038 | P3 | 高 | db / 仓储 | src-tauri/src/db/repo_books_meta.rs:129 | `get_or_create_quick_workspace` 先读后写，并发调用可产生两行快速工作区 |
| NM-039 | P3 | 已确认 | db / 设置 | src-tauri/src/db/repo_settings.rs:19 | 损坏的设置项被静默跳过，无任何提示 |
| NM-040 | P3 | 待验证 | db / 来源守卫 | src-tauri/src/db/source_guard.rs:254 | `is_network_path` 仅识别 UNC 前缀，映射盘符不受离线跳过保护 |
| NM-041 | P3 | 已确认 | media / 缩略图 | src-tauri/src/media/thumb.rs:29 | 缩略图命中缓存即返回且无版本戳，配合 `max-age=3600` 更新后最长滞后一小时 |
| NM-042 | P3 | 已确认 | media / PDF | src-tauri/src/media/reader.rs:157 | PDF 页码解析失败时静默回退到第 1 页 |
| NM-043 | P3 | 已确认 | media / 导入 | src-tauri/src/media/importer_scan.rs:102 | 文件夹 / 多图 / 压缩包三套扫描逻辑复制，修复需多处同步 |
| NM-044 | P3 | 已确认 | media / 导入 | src-tauri/src/media/importer.rs:263 | 递归导入的文件数与 ZIP 条目数无上限（深度上限 32 已有） |
| NM-045 | P3 | 高 | media / 字体 | src-tauri/src/media/fonts.rs:98 | 系统字体改用 nameID=16 族名，变体字重是否塌缩需真机验证 |
| NM-046 | P3 | 已确认 | media / 解码 | src-tauri/src/media/thumb.rs:44 | 三处 `image::load_from_memory` 未设置 `image::Limits` |
| NM-047 | P3 | 已确认 | commands / 导出 | src-tauri/src/commands/pipeline.rs:33 | `snapshot_registry` 在 async command 内同步执行模型 SHA-256；页内 `render_numbered_boxes` 同型 |
| NM-048 | P3 | 已确认 | export / 提交 | src-tauri/src/export/archive.rs:34 | 成品临时文件写在目标目录，崩溃时残留且启动清理不覆盖 |
| NM-049 | P3 | 已确认 | export / 提交 | src-tauri/src/export/export_fs.rs:249 | 防覆盖依赖系统保存对话框的确认，提交前存在 TOCTOU 窗口 |
| NM-050 | P3 | 已确认 | export / 会话 | src-tauri/src/export/session.rs:63 | `.owner` 写失败时暂存目录残留且永不被清理 |
| NM-051 | P3 | 已确认 | export / PDF | src-tauri/src/export/pdf_builder.rs:164 | `build_searchable_pdf` 无生产调用方 |
| NM-052 | P3 | 已确认 | commands / 导出 | src-tauri/src/commands/export.rs:171 | 三个 command 接受前端传入的任意文件系统路径（已有护栏，纵深防御建议） |
| NM-053 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/RegionListPanel.tsx:46 | 多选「合并 / 删除」按钮只检查整页锁，与键盘路径的三锁检查不一致 |
| NM-054 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/useRegionEdits.ts:104 | 单框保存失败时清空全部排队草稿 |
| NM-055 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/useWorkbenchState.ts:51 | 翻页被静默拦截，无任何提示 |
| NM-056 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/IssueMarkersPanel.tsx:52 | 打点创建未等待即清空备注，失败即丢输入 |
| NM-057 | P3 | 待验证 | 前端 / 工作台 | src/components/workbench/PageTextCanvasLayer.tsx:46 | 拖动期间整页重排，且无 devicePixelRatio 变化监听 |
| NM-058 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/TextExchangeModal.tsx:58 | 文本交换对整书 `Promise.all` 并发 IPC，无并发上限 |
| NM-059 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/usePageHistory.ts:24 | 撤销快照 Map 无跨页总量上限 |
| NM-060 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/TextExchangeModal.tsx:114 | 跨页导入部分失败即中断，剩余页不处理 |
| NM-061 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/useWorkbenchState.ts:157 | 流水线进度事件逐事件 `setState`，无节流 |
| NM-062 | P3 | 待验证 | 前端 / 工作台 | src/components/workbench/useCanvasStageDrag.ts:131 | `pointerup` 读取渲染闭包内的 state，快速操作可能取到旧值 |
| NM-063 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/WorkbenchCanvasStage.tsx:91 | 右键命中检测未使用 `resolveEffectiveBoxPx`，与其他命中路径口径不一 |
| NM-064 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/useRegionEdits.ts:63 | 用正则匹配后端中文错误文案来触发撤销自愈，后端改文案即静默失效 |
| NM-065 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/RegionStyleFields.tsx:72 | 样式数值输入与设置值解析缺前端钳制 / 有限性防护（后端有兜底） |
| NM-066 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/TypesetApplyFooter.tsx:14 | 「覆盖已手动精修的样式」默认勾选，「应用到整卷」无确认且不可撤销 |
| NM-067 | P3 | 已确认 | 前端 / 工作台 | src/components/workbench/WorkbenchModals.tsx:65 | 标签列表与外置字体加载失败被 `catch(() => undefined)` 吞掉 |
| NM-068 | P3 | 已确认 | 前端 / 入口 | src/main.tsx:6 | 全应用无 React ErrorBoundary，任一渲染异常即整树白屏 |
| NM-069 | P3 | 已确认 | 前端 / 导出 | src/lib/exportSinglePagePng.ts:31 | 单页导出在底图缺失时静默回退原图，全书导出同场景有确认 |
| NM-070 | P3 | 待验证 | 前端 / 文本交换 | src/lib/textExchange.ts:114 | 中心距离匹配按归一化阈值，外部 LabelPlus 文件若为像素坐标则匹配失效 |
| NM-071 | P3 | 已确认 | 前端 / 阅读器 | src/components/reader/ReaderPageSurface.tsx:87 | 三处 `<img>` 只处理 `onLoad`，加载失败时无占位或提示 |
| NM-072 | P3 | 已确认 | 前端 / 书架 | src/components/bookshelf/BookFormModal.tsx:103 | 新建书籍成功但导入首章失败时，既不刷新书架也不关弹窗 |
| NM-073 | P3 | 已确认 | 前端 / 阅读器 | src/components/reader/ReaderToolbar.tsx:88 | 选 webtoon 联动条漫布局后，布局改回单 / 双页时阅读方向仍是 webtoon |
| NM-074 | P3 | 已确认 | 前端 / 书架 | src/components/bookshelf/TagManagerModal.tsx:147 | 删除标签单击直发，无确认 |
| NM-075 | P3 | 已确认 | 前端 / 书架 | src/components/bookshelf/BookDetailModal.tsx:42 | `loadChapters` 无过期响应校验，快速切书时章节列表可能被旧书数据覆盖 |
| NM-076 | P3 | 高 | 前端 / 阅读器 | src/components/reader/ReaderPageView.tsx:66 | 滚动位置 300ms 防抖，直接关窗丢失最后一段位置 |
| NM-077 | P3 | 已确认 | 前端 / 设置页 | src/components/settings/GeneralSection.tsx:15 | `GeneralSection` 已无调用方 |
| NM-078 | P3 | 已确认 | 前端 / 设置页 | src/components/settings/FontsManageCard.tsx:40 | 文案称「重新扫描即可」，界面无字体重扫入口 |
| NM-079 | P3 | 已确认 | 前端 / 设置页 | src/pages/SettingsPage.tsx:184 | 恢复信任确认的多行来源预览被单个 `<p>` 折叠成一行 |
| NM-080 | P3 | 已确认 | 前端 / 设置页 | src/components/settings/ModelsSection.tsx:135 | http_plugin 凭据「清除」无确认，同页供应商的清除 Key 有确认 |
| NM-081 | P3 | 已确认 | 前端 / 设置页 | src/components/settings/BackupSection.tsx:168 | 恢复确认文案未明示将整库替换当前书架 |
| NM-082 | P3 | 已确认 | commands / 设置 | src-tauri/src/commands/settings_validation.rs:145 | 白名单 37 键中约 12 键无值域校验，非法值入库后静默回落默认 |
| NM-083 | P3 | 高 | commands | src-tauri/src/commands/books.rs:111 | 多个同步 command 直接做目录级删除、字体目录遍历等重 IO |
| NM-084 | P3 | 已确认 | commands / 设置 | src-tauri/src/commands/settings.rs:157 | `delete_provider` 先删库后删凭据，凭据删除失败时留下孤儿凭据且界面显示失败 |
| NM-085 | P3 | 已确认 | 测试 | src-tauri/src/tests_phase2.rs:167 | 两个门禁测试被 `#[ignore]` 且 CI 无替代覆盖；冒烟测试结果未断言，失败消息不实 |
| NM-086 | P3 | 已确认 | 测试 | src-tauri/src/tests_audit_round3.rs:158 | 三处测试注释声称的行为没有任何断言 |
| NM-087 | P3 | 高 | 测试 | src-tauri/src/tests_final_audit_r5_pipe.rs:240 | 断言依赖 120ms 写锁延迟与 8×12ms sleep 的真实调度 |
| NM-088 | P3 | 已确认 | 测试 | src-tauri/src/tests.rs:36 | `TempDirGuard::drop` 仅重试一次即静默放弃 |
| NM-089 | P3 | 高 | 测试 | src-tauri/src/tests_logging_and_fixes.rs:33 | `LogDirGuard` 切换进程级全局日志目录，私有测试锁与并行测试互扰 |
| NM-090 | P3 | 高 | 测试 | src-tauri/src/tests_phase4_export.rs:177 | 两个测试经 `scan_models_dir` 只读探测真实 Windows 凭据管理器 |
| NM-091 | P3 | 已确认 | 测试 | src-tauri/src/tests_workbench_enhancements.rs:58 | 双独立锁回归测试只覆盖 `inpaint_locked` 与 `region_locked`，`translation_locked` 等路径无测试 |
| NM-092 | P3 | 已确认 | 文档 / 规范 | MODEL_PLUGIN_SPEC.md:112 | 多份规范互相矛盾或与代码不符（凭据账户名、目录清单、版本号、`thumb` 路由等） |
| NM-093 | P3 | 已确认 | 文档 / 导出 | src-tauri/src/export/archive.rs:24 | 超分导出的 WebP 实为无损编码，与 AGENTS.md §3「WebP (q=90)」不符 |
| NM-094 | P3 | 已确认 | 文档 / 构建 | src-tauri/Cargo.toml:34 | ort `download-binaries` 使默认 CPU 构建也需联网，前置环境文档未提及 |
| NM-095 | P3 | 已确认 | CI | .github/workflows/ci.yml | CI 未纳入 `--features cuda` check、clippy、fmt 与前端 lint；300 行扫描不含 `examples` |
| NM-096 | P3 | 已确认 | tools / 对拍 | tools/model-bench/bench.py:161 | 边缘对比图按第一个参考框裁剪，而非掩膜外接框 |
| NM-097 | P3 | 已确认 | tools / 对拍 | tools/model-bench/gen_pytorch_ref.py:188 | 对拍缺「逐字一致率」与预处理逐像素比对，对齐铁律无证明机制 |
| NM-098 | P3 | 已确认 | tools / 前端测试 | tools/web-tests/canvasGeometry.test.ts:21 | 前端测试只覆盖纯函数，无组件与有状态 hook 测试 |

## 3. 问题单全文

字段说明：**维度 / 违反**指向第 5 节检查项编号与具体规范条款；**证据**为源文件逐字摘录（首行即标题中的行号）；**涉及文件**为修复预计要改动的文件；**冲突组**见第 7 节。验收标准中「新增测试」的名称为建议，可自行调整，但断言内容应保留。

### 3.1 P0 阻断（1 条）

### NM-001 · P0 · 已确认 · src-tauri/src/pipeline/brush_ops.rs:114 · `restore_clean_brush_sync`
- 维度 / 违反：R10 — AGENTS.md §5「严禁静默覆盖人工精修……严禁整页覆盖破坏 `inpaint_locked` 修图结果」
- 问题：还原笔刷把笔刷轨迹内的像素一律替换为原图像素，既不查询该页的 `inpaint_locked` 框，也不像同目录的涂抹重擦笔刷那样构建并扣除 5px 保护掩膜。用户在含有擦除锁定框的页面上使用还原笔刷并划过该框（半径最大为长边的 25%），锁定框内的人工修图底图即被原图（含原文）覆盖。
- 证据：
```rust
    let (book_id, raw_rgb, mut clean_rgb) = load_brush_base_buffers(db, page_id, strokes, radius_norm, "还原笔刷", false)?;
    for idx in 0..seg_count {
                if dist_sq_to_segment(px, py, ax, ay, bx, by) <= r_sq {
                    let off = ((y * w + x) * 3) as usize;
                    clean_rgb.rgb[off..off + 3].copy_from_slice(&raw_rgb.rgb[off..off + 3]);
                }
```
（对照 `src-tauri/src/pipeline/brush_inpaint.rs:29、46-49、69`，涂抹重擦笔刷的正确写法：）
```rust
    let has_locked = all_regions.iter().any(|r| r.inpaint_locked);
        build_region_mask(w, h, &refs, None, 5)
                    if locked_mask.as_ref().is_none_or(|lm| lm.data[p_idx] == 0) {
```
- 影响：擦除锁所保护的精修结果被静默销毁；前端在该操作后清空撤销栈（见 NM-016），无法 `Ctrl+Z`；全程无任何提示。
- 修复方向：与涂抹重擦笔刷对齐——入口读取 `list_page_regions`，对 `inpaint_locked` 框用 `build_region_mask(w, h, &refs, None, 5)` 生成保护掩膜，逐像素写入前跳过掩膜内像素；若整条轨迹完全落在保护掩膜内，返回 `AppError::Validation` 并提示先解锁。不要采用「先写文件再回滚」的做法。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `restore_brush_respects_inpaint_locked`——页面含一个 `inpaint_locked = 1` 的框，先用涂抹笔刷改写底图后加锁，再用还原笔刷划过该框，断言锁定框及其 5px 外环内像素不变、框外像素等于原图；手动验证同场景。
- 涉及文件：src-tauri/src/pipeline/brush_ops.rs（对照 src-tauri/src/pipeline/brush_inpaint.rs）
- 冲突组：G1

### 3.2 P1 严重（3 条）

### NM-002 · P1 · 已确认 · src-tauri/src/ai/detector_bbox.rs:10 · `expand_region_bbox`
- 维度 / 违反：C1 — 运行时可达路径上的 panic
- 问题：`f32::clamp(min, max)` 在 `min > max` 时 panic。第 10 行的下界是 `tx0 + 0.002`，只要 `tx0 > 0.998` 就大于上界 1.0；第 11 行同理；第 25–26 行的 bubble 分支下界为 `bx0 + 0.004`，阈值为 0.996。检测模型输出贴右边缘或下边缘的框（经 sigmoid 与反归一化后出现 0.999 附近的值并不罕见）即触发；输入含 NaN 时 `clamp` 同样 panic。唯一生产调用点是 `detector_rfdetr.rs:256`，位于 `spawn_blocking` 内，panic 被转成 `JoinError`，该页检测失败，重试必然复现。
- 证据：
```rust
    let tx0 = text_box[0].clamp(0.0, 1.0);
    let ty0 = text_box[1].clamp(0.0, 1.0);
    let tx1 = (text_box[0] + text_box[2].max(0.002)).clamp(tx0 + 0.002, 1.0);
    let ty1 = (text_box[1] + text_box[3].max(0.002)).clamp(ty0 + 0.002, 1.0);
        let bx1 = (bb[0] + bb[2].max(0.004)).clamp(bx0 + 0.004, 1.0);
        let by1 = (bb[1] + bb[3].max(0.004)).clamp(by0 + 0.004, 1.0);
```
- 影响：含贴边文本框的页面，检测阶段每次都失败，无法进入后续阶段；错误信息是任务 panic，而不是可理解的原因。
- 修复方向：把下界写成 `(tx0 + 0.002).min(1.0)`（bubble 分支同理）；或在函数入口对非有限值直接返回原框。为 `expand_region_bbox` 补单测，覆盖贴边与 NaN 输入。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `expand_region_bbox_edge_cases_do_not_panic`——对 `[1.0, 1.0, 0.0, 0.0]`、`[0.999, 0.5, 0.05, 0.1]`、`[f32::NAN, 0.1, 0.1, 0.1]` 以及 bubble `[0.997, 0.2, 0.05, 0.1]` 调用，断言不 panic 且结果各分量落在 0..=1。
- 涉及文件：src-tauri/src/ai/detector_bbox.rs
- 冲突组：G2

### NM-003 · P1 · 已确认 · src-tauri/src/db/repo_chapters.rs:252 · `delete_chapter`
- 维度 / 违反：R9 — DB_SCHEMA.md §3「写缓存与删缓存前核对全库来源路径」
- 问题：`delete_chapter` 级联删除页面行之后，直接逐个 `remove_file` 章节底图缓存，没有调用 `db.reject_referenced_cache`；同类的 `delete_book`（repo_books.rs:273）与 `reset_quick_workspace`（repo_books_meta.rs:173）都调用了。`source_guard` 的 `Overlap::Tainted` 状态表示库中存在解析到缓存目录的来源路径（历史导入或外部改动所致），此时删缓存必须逐目标比对，而 `delete_chapter` 缺这一步。
- 证据：
```rust
    for rel in clean_rels {
        if let Some(abs) = db.paths().resolve_clean_image(&rel) {
            if abs.is_file() {
                let _ = std::fs::remove_file(abs);
            }
        }
    }
```
（对照 `src-tauri/src/db/repo_books.rs:273`：`db.reject_referenced_cache(&cache_dir)?;`）
- 影响：仅当库处于 Tainted 状态、且被删章节的底图恰为被引用文件时，会删除被引用的原件。触发前提苛刻，但这是 §3 明文红线的执行缺口。
- 修复方向：在循环删除前对每个待删目标调用 `db.reject_referenced_cache`（函数已持 `lock_source_commit`，满足调用前提），命中即返回错误并中止删除。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `delete_chapter_rejects_referenced_clean_cache`——构造一本来源路径指向 `cache/clean/` 下某底图的书，再对拥有该底图的章节调用 `delete_chapter`，断言返回错误且文件仍在。
- 涉及文件：src-tauri/src/db/repo_chapters.rs
- 冲突组：G3

### NM-004 · P1 · 已确认 · src/components/bookshelf/BookDetailModal.tsx:126 · `handleDeleteChapter`
- 维度 / 违反：R10 邻近 / 数据安全 — 人工精修成果的一次误点即不可逆销毁，且没有确认步骤
- 问题：章节列表的垃圾桶按钮单击即调用 `api.deleteChapter`，没有确认对话框；成功提示写「已移除章节「x」（磁盘原文件未受影响）」，按钮标题是「移除章节」。后端 `DELETE FROM chapters` 经 `pages.chapter_id ... ON DELETE CASCADE` 与 regions 的级联外键，销毁该章全部页面的译文、排版样式、`translation_locked` / `inpaint_locked` / `manual_edited` 标志和章节底图缓存，工作台的撤销栈无法恢复。同一应用的删除书籍（BookshelfPage.tsx:276、282）、删除供应商、删除备份都有确认框。
- 证据：
```tsx
  const handleDeleteChapter = async (ch: ChapterSummary) => {
    if (!book) return;
    setBusy(true);
    try {
      await api.deleteChapter(ch.id);
      await loadChapters(book.id);
      await onRefreshBooks();
      onNotify('info', `已移除章节「${ch.title}」（磁盘原文件未受影响）`);
```
（按钮 `src/components/bookshelf/BookDetailModal.tsx:253`：`<Button size="icon" variant="ghost" disabled={busy} onClick={() => void handleDeleteChapter(ch)} title="移除章节"><Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" /></Button>`；级联：`schema.rs:39` `chapter_id        TEXT REFERENCES chapters(id) ON DELETE CASCADE`）
- 影响：一次误点 → 该章全部翻译与精修成果不可逆丢失。原文件不受影响，但需要重跑整章流水线并重做精修。
- 修复方向：删除章节前弹出 `ConfirmDialog`，文案明示「将删除本章 N 页的译文、排版与擦除底图，磁盘原文件不受影响，此操作不可撤销」；按钮标题与成功提示把「移除」改为「删除」。
- 验收标准：`npm run typecheck` 通过；手动验证点击垃圾桶先出现确认框，取消后章节仍在；若引入组件测试，断言未确认时不调用 `deleteChapter`。
- 涉及文件：src/components/bookshelf/BookDetailModal.tsx
- 冲突组：G9（验收时与 NM-003 一起回归 `delete_chapter`）

### 3.3 P2 一般（19 条）

### NM-005 · P2 · 已确认 · src-tauri/src/pipeline/retypeset.rs:122 · `run_retypeset_page`
- 维度 / 违反：R10 — AGENTS.md §5「严禁静默覆盖人工精修」
- 问题：流水线末尾的「重新排版渲染」阶段调用 `apply_typeset_to_page(&db_c, &pid, true)`，第三个参数硬编码为 `true`，使 retypeset.rs:63-65 的保护（`if !override_manual && manual_edited != 0` 时 `continue`）永不生效。凡未加框锁、译锁，但被用户手动调过样式（`manual_edited = 1`）的气泡，在每次整卷流水线、单页流水线、失败页重跑结束时都会被全局排版样式覆盖。工作台的手动入口（`apply_typeset_settings`）由用户勾选决定是否覆盖，两个入口行为不一致。
- 证据：
```rust
    report_step("typeset", "started", None, Some(page_id), "重新排版渲染");
    let db_c = db.clone();
    let pid = page_id.to_string();
    tokio::task::spawn_blocking(move || apply_typeset_to_page(&db_c, &pid, true))
        .await
        .map_err(|e| AppError::Channel(e.to_string()))??;
```
- 影响：跑一次流水线 → 此前手动调好的字号、位置、描边等样式全部被重置，且不可撤销（见 NM-016）。
- 修复方向：**项目所有者已确认（见 7.4 第 2 项）**：流水线入口改为传入 `false`，只对 `manual_edited = 0` 的框排版，手动调过的气泡保持原样；不增加运行前的确认步骤。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；同步修改 tests_workbench_enhancements.rs 中以 `override = true` 调用的断言（见 NM-091）；新增测试 `pipeline_retypeset_keeps_manual_edited`——构造一个 `manual_edited = 1` 且未加锁的框，跑单页流水线后断言其 `style_json` 不变。
- 涉及文件：src-tauri/src/pipeline/retypeset.rs、src-tauri/src/tests_workbench_enhancements.rs
- 冲突组：G4

### NM-006 · P2 · 已确认 · src-tauri/src/pipeline/orchestrator.rs:179 · `run_book_pages`
- 维度 / 违反：P7（取消）、P9（任务收尾）、C3
- 问题：取消标志只在页与页之间检查。`PageRunConfig`（page_runner.rs:36-51）与 `run_single_page` 的签名都没有取消令牌，点击「停止」后，当前页剩余的 OCR、翻译、擦除阶段仍会跑完；`send_chat_once` 的 reqwest 请求没有取消通道，单次请求超时上限 600 秒。这期间 `pipeline_lock` 一直被占用，用户无法开始其他操作。
- 证据：
```rust
    for (idx, page) in pages.iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            canceled = true;
            break;
        }
```
（`src-tauri/src/ai/translate.rs:150`：`let timeout = Duration::from_secs(cfg.timeout_secs.clamp(15, 600));`）
- 影响：长卷翻译中点「停止」→ 要等当前页与在途 LLM 请求完成才真正停止，最坏接近一次请求超时。
- 修复方向：把 `cancel_flag` 传入页内各阶段并在阶段边界检查；翻译请求用 `tokio::select!` 与取消通知竞争，取消时直接 drop 请求 future。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `cancel_aborts_inflight_translation`——mock 服务器延迟 5 秒响应，启动后 200ms 触发取消，断言 `run_book_pages` 在 1 秒内以 canceled 返回；手动验证点「停止」后进度面板 2 秒内进入已取消状态。
- 涉及文件：src-tauri/src/pipeline/orchestrator.rs、src-tauri/src/pipeline/staggered.rs、src-tauri/src/pipeline/page_runner.rs、src-tauri/src/ai/translate.rs、src-tauri/src/commands/pipeline.rs
- 冲突组：G4

### NM-007 · P2 · 已确认 · src-tauri/src/db/repo_regions.rs:167 · `ocr_write_sql`
- 维度 / 违反：P5 — AGENTS.md §2「颜色分析：……原文字色、描边色、底色与字号」
- 问题：`OCR_WRITE_HEAD` 把字号写成 `CASE WHEN manual_edited = 1 THEN font_size ELSE NULL END`，非手动框的字号一律置空。函数签名的 `font_size` 形参绑定到 `?5`，但 SQL 文本从未引用 `?5`。调用方 page_stages.rs:225 把颜色分析得到的字号传入后被静默丢弃，自动排版只能靠前端的 `autoFontFit` 重新估算。
- 证据：
```rust
const OCR_WRITE_HEAD: &str = "UPDATE regions
     SET source_text = ?1,
         text_color = CASE WHEN manual_edited = 1 THEN text_color ELSE ?2 END,
         stroke_color = CASE WHEN manual_edited = 1 THEN stroke_color ELSE COALESCE(?3, stroke_color) END,
         bg_color = CASE WHEN manual_edited = 1 THEN bg_color ELSE ?4 END,
         font_size = CASE WHEN manual_edited = 1 THEN font_size ELSE NULL END,
         writing_mode = CASE WHEN manual_edited = 1 THEN writing_mode ELSE ?6 END,
```
- 影响：颜色分析阶段的字号采样结果不落库，排版失去接近原作的字号初值；字号差异大的页面（韩漫彩字、拟声词）影响更明显。
- 修复方向：把 ELSE 分支改为 `?5`，即 `CASE WHEN manual_edited = 1 THEN font_size ELSE ?5 END`。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `ocr_write_persists_font_size`——对未手动编辑的框调用 OCR 写回并传入字号 18.0，断言读回 `font_size == Some(18.0)`；对 `manual_edited = 1` 的框断言原值不变。
- 涉及文件：src-tauri/src/db/repo_regions.rs（核对调用方 src-tauri/src/pipeline/page_stages.rs）
- 冲突组：G3（与 G4 共享 page_stages.rs）

### NM-008 · P2 · 已确认 · src-tauri/src/pipeline/region_ops.rs:103 · `resolve_detector_conf_threshold`
- 维度 / 违反：P1、P2、M3 — `model.json` 的 `defaults.conf_threshold`（MODEL_PLUGIN_SPEC.md §3、:39）；`DetectorEngine` 的两个实现对 `set_conf_threshold` 的响应不一致
- 问题：两个检测器对全局阈值的响应不一致。(1) 主力 RF-DETR：设置缺失或读取失败时，`resolve_detector_conf_threshold` 返回 `Some(0.28)` 而不是 `None`。page_stages.rs:92 每次检测前都用返回值调用 `set_conf_threshold`，于是 RF-DETR 的 `model.json` 里写的 `defaults.conf_threshold`（detector_rfdetr.rs:47-48）被全局值覆盖，traits.rs:42 中「传入 `None` 表示沿用模型默认」的分支不可达。(2) 备用 RT-DETR：`RtDetrDetector` 没有覆写 `set_conf_threshold`，沿用 trait 的空实现（traits.rs:42），全局设置对它完全无效；它用的是自己 `model.json` 的 `conf_threshold`，缺省 0.35（detector_rtdetr.rs:51-54、118）。也就是说，设置页的「检测阈值」只对主力模型生效，切到备用模型后调整没有任何作用，界面上没有提示；而 `MODEL_PLUGIN_SPEC.md:39` 示例里的 0.35 对主力模型不生效。
- 证据：
```rust
pub fn resolve_detector_conf_threshold(db: &DbManager) -> Option<f32> {
    let Ok(settings) = repo_settings::get_all_settings(db) else { return Some(0.28); };
    let val = settings
        .get("detector.conf_threshold")
        .and_then(|v| v.as_f64())
        .map(|v| (v as f32).clamp(0.15, 0.65))
        .unwrap_or(0.28);
    Some(val)
}
```
（备用检测器没有覆写该方法，沿用 trait 的空实现，`src-tauri/src/ai/traits.rs:41-42`：）
```rust
    /// 动态调整文本检测置信度阈值（None 表示沿用模型自身默认值）
    fn set_conf_threshold(&self, _conf: Option<f32>) {}
```
（`src-tauri/src/ai/detector_rtdetr.rs:51-54` 与 `:118`，备用检测器只用自己的 `model.json` 阈值：）
```rust
        let conf = def
            .and_then(|v| v.get("conf_threshold"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.35) as f32;
```
- 影响：主力模型的 `model.json` 阈值被忽略，配置看上去正确却不生效，问题难以排查；备用模型则相反，用户在设置页调阈值不起作用，容易误以为阈值已经生效。
- 修复方向：**项目所有者已确认不改检测逻辑、只改文档（见 7.4 第 3 项）**。在 MODEL_PLUGIN_SPEC.md §3 如实写明两个检测器的现状：主力 RF-DETR 由应用全局阈值（设置项 `detector.conf_threshold`，缺省 0.28）覆盖 `model.json` 的 `defaults.conf_threshold`，该字段对主力模型不生效；备用 RT-DETR 不受全局阈值影响，以 `model.json` 的 `conf_threshold` 为准（缺省 0.35）。并在设置页与工作台的检测阈值输入处加一句「仅对主力模型生效」。如果希望备用模型也服从全局阈值，需要改代码（让 `RtDetrDetector` 覆写 `set_conf_threshold`），但那会让它偏离参考实现使用的 0.35，与 NM-023 的对拍达标冲突，做之前要先解决这一点。
- 验收标准：MODEL_PLUGIN_SPEC.md §3 分别写明两个检测器的阈值来源，并与上文的现状一致；设置页检测阈值处出现「仅对主力模型生效」的说明；`cargo check --manifest-path src-tauri/Cargo.toml --all-targets` 与 `npm run typecheck` 通过（检测逻辑没有改动）。
- 涉及文件：MODEL_PLUGIN_SPEC.md、src/components/settings/PipelineDefaultsCard.tsx、src/components/workbench/WorkbenchTranslationAdvanced.tsx（后两个只是文案；检测逻辑不改）
- 冲突组：G13（文档）；两处文案分别由 G10、G8 的 agent 顺手改

### NM-009 · P2 · 高 · src-tauri/src/db/pool.rs:128 · 单写者线程闭包 `start_inner`
- 维度 / 违反：C2 — 被吞掉的 panic 使单写者通道永久失效
- 问题：单写者线程在 `while let Ok(task) = rx.recv()` 循环里直接调用 `task(&mut conn)`，任一写闭包 panic 都会让线程退出，发送端随之全部失效；`Drop` 里的 `let _ = h.join()` 吞掉了 panic。此后所有 `db.write` / `db.write_async` 都返回「投递写任务失败」，直到重启应用。生产代码的 unwrap 密度很低（37 处中 31 处在测试模块），触发概率小，但后果是全部写能力瘫痪。
- 证据：
```rust
                while let Ok(task) = rx.recv() {
                    task(&mut conn);
                }
```
- 影响：任一写闭包 panic → 之后所有保存、流水线状态落盘、备份都失败，界面只能不断报错。
- 修复方向：用 `std::panic::catch_unwind`（`AssertUnwindSafe`）包住每个 task，把 panic 转成 `AppError` 返回给调用方并写入 errors.jsonl，线程继续存活。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `writer_thread_survives_panicking_task`——投递一个会 panic 的闭包，断言该次调用返回 Err，随后投递正常写入并断言成功。
- 涉及文件：src-tauri/src/db/pool.rs
- 冲突组：G3

### NM-010 · P2 · 已确认 · src-tauri/src/ai/upscale_ort.rs:195 · `upscale_tiled_with`
- 维度 / 违反：C7 — 超大输入没有输出上限（内存占用）
- 问题：`upscale_tiled_with` 按整张输出图一次性分配累加缓冲 `acc`（f32 × 3 通道）与 `wsum`（f32），没有输出像素上限。图片导入通道允许到 128MP，按 4 倍超分即 512MP 输出，仅这两个缓冲就约 8GB。
- 证据：
```rust
    let out_w = (rgb.width as f32 * actual_sx).round().max(1.0) as u32;
    let out_h = (rgb.height as f32 * actual_sy).round().max(1.0) as u32;
    let mut acc = vec![0.0_f32; (out_w as usize) * (out_h as usize) * 3];
    let mut wsum = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
```
- 影响：对大页开启超分导出 → 数 GB 内存分配，轻则导出因内存不足中止，重则拖垮系统。
- 修复方向：分配前按 `out_w * out_h` 设上限（可复用图片通道的 128MP，或做成可配置项），超限返回 `AppError::Validation` 并提示降低倍率或关闭超分；也可以改为按瓦片流式写出。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `upscale_rejects_oversized_output`——构造使输出超过上限的输入，断言返回 `AppError::Validation`。
- 涉及文件：src-tauri/src/ai/upscale_ort.rs
- 冲突组：G5

### NM-011 · P2 · 已确认 · src-tauri/src/ai/upscale_ort.rs:264 · `OrtUpscaler::upscale`
- 维度 / 违反：P2 — `UpscaleEngine` 契约；MODEL_PLUGIN_SPEC.md §3 `defaults.scale`（范围 2..4）
- 问题：`OrtUpscaler::upscale` 用 `let _ = self.default_scale;` 把模型默认倍率丢弃。唯一调用方 export/session.rs:169 传入 `scale = 0`，而 `req = if scale >= 2 { scale } else { 0 }` 使倍率一致性校验永不生效。`model.json` 写了 `defaults.scale` 的模型，实际倍率取决于引擎内部推断，与声明脱钩。
- 证据：
```rust
impl UpscaleEngine for OrtUpscaler {
    fn upscale(&self, rgb: &ImageBuffer, scale: u8) -> AppResult<ImageBuffer> {
        let req = if scale >= 2 { scale } else { 0 };
        let _ = self.default_scale;
        upscale_tiled_with(rgb, req, TILE_SIZE, OVERLAP, |tile| self.run_tile(tile))
    }
}
```
- 影响：模型声明的放大倍率不生效；导出结果尺寸与预期不符时无从校验。
- 修复方向：`scale == 0` 时回落到 `self.default_scale`，并保留倍率一致性校验。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `upscale_uses_default_scale_when_unspecified`——构造 `defaults.scale = 2` 的插件并以 0 调用，断言输出宽高是输入的 2 倍；同步修正 tests_phase4_fixes.rs:219-225 的注释与断言（见 NM-086）。
- 涉及文件：src-tauri/src/ai/upscale_ort.rs
- 冲突组：G5

### NM-012 · P2 · 已确认 · src-tauri/src/ai/idle_reaper.rs:12 · `DEFAULT_IDLE_RELEASE_SECS`
- 维度 / 违反：M3 — MODEL_PLUGIN_SPEC.md §4「空闲超过 60 秒后主动释放」
- 问题：代码默认值是 300 秒，可配范围 60..=3600 秒，规范写的是 60 秒。300 秒是未提交改动中有意引入的产品决策（tests_staggered.rs:141 把断言改成 `unload_cnt == 1`，注释写「保持 5 分钟驻留」），代码与测试自洽，只有规范文本没有同步。同处「整卷批翻结束即释放」默认关闭，也与规范描述不符。
- 证据：
```rust
pub const DEFAULT_IDLE_RELEASE_SECS: u64 = 300;
pub const IDLE_CHECK_INTERVAL_SECS: u64 = 30;

/// 从数据库读取闲置自动释放阈值（0 表示关闭；其余有效值限制在 60..=3600 秒，默认 300 秒）
pub fn read_idle_release_secs(db: &DbManager) -> u64 {
```
- 影响：按规范验收会误判；与 Ollama 共存 16GB 显存时，模型要多驻留 4 分钟才释放。
- 修复方向：**项目所有者已确认保留 300 秒（见 7.4 第 1 项）**：修订 MODEL_PLUGIN_SPEC.md §4 与 staggered.rs:199-200 的说明（默认 300 秒、可配 60..=3600 秒、批翻结束释放默认关闭）。代码与测试都不改。
- 验收标准：MODEL_PLUGIN_SPEC.md §4 不再有「空闲超过 60 秒」的表述，写明默认 300 秒；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 的结果与基线一致（代码未改动）。
- 涉及文件：MODEL_PLUGIN_SPEC.md、src-tauri/src/pipeline/staggered.rs（仅注释）
- 冲突组：G13（staggered.rs 的注释由 G4 的 agent 顺手改）

### NM-013 · P2 · 已确认 · src-tauri/src/media/importer.rs:147 · `import_archive`
- 维度 / 违反：C7、S5（导入健壮性）
- 问题：ZIP 条目名直接取 `entry.name()`。条目没有置 UTF-8 标志（bit 11）时，ZIP crate 按 CP437 解码，日文、中文文件名变成乱码串。乱码串被写入 `pages.rel_path` 并参与 `natord::compare` 排序，页序因此错乱。同根因在 importer_scan.rs:73。由 Windows 资源管理器或部分日文打包工具压出的 CBZ 常见这种情况。
- 证据：
```rust
        let name = entry.name().to_string();
        if !is_ignored_archive_entry(&name) && is_supported_image(Path::new(&name)) {
            entry_names.push(name);
        }
    }
    if entry_names.is_empty() {
        return Err(AppError::Validation("压缩包内未找到支持的图片条目".to_string()));
    }
    entry_names.sort_by(|a, b| natord::compare(a, b));
```
- 影响：导入这类 CBZ → 书架页序错乱。因为按 `rel_path` 仍能读到图，问题很隐蔽。
- 修复方向：条目名含非 ASCII 且未置 UTF-8 标志时，把 CP437 解码结果按 Shift-JIS / GBK / UTF-8 重新解码；至少在检测到乱码时给出提示。两处同步修改。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `import_archive_decodes_cp437_names`——用未置 UTF-8 标志、文件名为 Shift-JIS 编码的 `001_あ.png` 等条的 ZIP 导入，断言 `rel_path` 不是乱码且页序正确。
- 涉及文件：src-tauri/src/media/importer.rs、src-tauri/src/media/importer_scan.rs
- 冲突组：G6

### NM-014 · P2 · 已确认 · src-tauri/src/media/pdf_raster.rs:200 · `extract_pdf_page_raster`
- 维度 / 违反：S5 —「PDF 解析的资源耗尽」、C7
- 问题：图片通道有 `MAX_PAGE_BYTES` 与 128MP 预检，PDF 通道没有任何对应闸门。(a) `Document::load` 把整档 PDF 载入内存，没有文件大小上限（reader.rs:45、importer_pdf.rs:18）；(b) 页面图像流 `decompressed_content()` 没有输出上限；(c) pdf_geometry.rs:239 的 `q` 运算符压栈没有深度上限。需要恶意或损坏的 PDF 才会触发。
- 证据：
```rust
    let raw = if stream.dict.get(b"Filter").is_ok() {
        let mut temp_dict = stream.dict.clone();
        temp_dict.remove(b"Subtype");
        lopdf::Stream::new(temp_dict, stream.content.clone())
            .decompressed_content()
            .map_err(|e| {
                AppError::Pdf(format!(
                    "PDF 第 {page_num} 页图像流解压失败 ({:?}): {e}，请转为图片或 CBZ 后导入",
```
- 影响：导入恶意或损坏的 PDF → 内存耗尽或进程被系统终止。lopdf 的 `decompressed_content` 是完整解压后才返回，事后检查阻止不了分配。
- 修复方向：解压前按声明的 `Width × Height × bpp` 与流 `/Length` 的压缩比做启发式拒绝（例如预估输出超过 512MB 或压缩比超过 1000 倍即拒绝）；`Document::load` 前加文件大小上限；`q` 压栈设上限。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `pdf_rejects_decompression_bomb`——构造声明 65535×65535、内容流极小的 PDF，断言导入返回 `AppError::Validation` 而不是内存耗尽。
- 涉及文件：src-tauri/src/media/reader.rs、src-tauri/src/media/importer_pdf.rs、src-tauri/src/media/pdf_raster.rs、src-tauri/src/media/pdf_geometry.rs
- 冲突组：G6

### NM-015 · P2 · 高 · src-tauri/src/export/session.rs:43 · `begin_with_lease`
- 维度 / 违反：C2 — 全局锁租约泄漏导致状态不一致
- 问题：`begin_export_session` 把 `acquire_export()` 得到的 `ExportLease`（`pipeline_lock` 的 `OwnedMutexGuard`）存进会话表。会话表只有 `finalize_session`（session.rs:225）与 `cancel_session`（:284）两处 `remove(session_id)`，没有超时回收，也没有页面重载清理。前端正常的出错路径是安全的（`src/components/export/ExportBookModal.tsx:161-162` 在 catch 里 cancel），但 `!await confirmFallback(message)`（:127，缺少擦除底图时的确认对话框）等待期间，侧边栏切页不会被拦截（`src/App.tsx:80` 只拦 `currentActivity() === 'saving'`），书架页连同导出弹窗一起被卸载，`runExport` 永久挂起，会话既不 finalize 也不 cancel。
- 证据：
```rust
    /// 界面入口：调用方必须已持有导出锁（与流水线、精修写入互斥），锁随会话生存
    pub(crate) fn begin_with_lease(&self, db: &DbManager, input: BeginExportInput, lease: crate::state::ExportLease) -> AppResult<String> {
        self.begin_inner(db, input, Some(lease))
    }
```
（两处移除点都是 `.remove(session_id)`：session.rs:225、284）
- 影响：此后流水线、精修保存、备份、导入、删书、再次导出全部被 `try_acquire_lock` 拒绝并提示「当前正在执行「导出」」，直到重启应用。未做运行期复现，触发路径由代码推出，故确信度为「高」。
- 修复方向：(a) 后端给会话加 `last_activity`，在 idle_reaper 的巡检中把空闲超过阈值（如 30 分钟）且没有 in-flight 写入的会话移出会话表（drop 即释放租约）并清理暂存目录；(b) 前端在 `ExportBookModal` 卸载时调用 cancel（`useEffect` cleanup），并把「导出进行中」纳入 `workbenchActivity` 的切页拦截。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过；新增测试 `export_session_lease_reclaimed_after_timeout`——begin 之后不 finalize、不 cancel，推进超时逻辑后断言 `try_acquire_lock` 成功；手动验证：导出弹窗停在「使用原图继续」确认框时切到设置页再切回，流水线仍可启动。
- 涉及文件：src-tauri/src/export/session.rs、src-tauri/src/export/session_state.rs、src/components/export/ExportBookModal.tsx、src/App.tsx
- 冲突组：G7

### NM-016 · P2 · 已确认 · src/components/workbench/useWorkbenchState.ts:249 · `handleCommitBrushStroke`
- 维度 / 违反：W1 — AGENTS.md §3「页面级 Undo / Redo（`Ctrl+Z` / `Ctrl+Y`）操作历史栈」
- 问题：以下操作完成后撤销历史被清空，而不是入栈：笔刷提交后 `history.clearHistory(activePage.id)`（useWorkbenchState.ts:249）；「应用到全部 / 整卷」后 `history.clearAll()`（:210）；流水线结束（:168、188、226）；单框重擦、OCR、重译完成后 `st.clearPageHistory(st.activePage.id)`（`src/pages/WorkbenchPage.tsx:104-123` 的 `regionJob`）。根因是这些操作会更新 `pages.updated_at`，旧快照的乐观锁必然失败，于是选择了清栈。代价是该页此前全部精修操作失去撤销能力。
- 证据：
```tsx
      const updated = cfg.toolMode === 'inpaint_brush'
        ? await api.inpaintCleanBrush(activePage.id, points, radiusNorm)
        : await api.restoreCleanBrush(activePage.id, points, radiusNorm);
      history.clearHistory(activePage.id);
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
```
- 影响：做了几十步精修之后用一次还原笔刷或单框重译 → 整页撤销栈消失，之前的误操作再也无法撤销；与 NM-001 叠加时底图被覆盖且不可恢复。
- 修复方向：这类「后端数据整体变化」的操作完成后，把操作前的快照作为一步入栈（撤销时经 `sync_page_regions_snapshot` 写回），至少让译文与样式类变更（单框重译、OCR、应用排版）可撤销；底图像素类操作（笔刷、重擦）在撤销时提示「底图修改不可撤销，仅还原文本与样式」。
- 验收标准：`npm run typecheck` 通过；新增测试 `history_keeps_prior_steps_after_region_job`——模拟 `retranslateRegion` 完成后断言 `past.length` 不为 0 且 undo 能恢复重译前的译文；手动验证单框重译后 `Ctrl+Z` 生效。
- 涉及文件：src/components/workbench/useWorkbenchState.ts、src/components/workbench/usePageHistory.ts、src/pages/WorkbenchPage.tsx
- 冲突组：G8

### NM-017 · P2 · 高 · src/components/workbench/useInspectorDraft.ts:159 · `scheduleUpdate` / `flush`
- 维度 / 违反：R10 邻近、C4 — `manual_edited` 被非用户提交的输入法中间态置位
- 问题：译文输入框是受控 textarea，没有处理 composition 事件；输入变化经 400ms 防抖 `flush` 落库，草稿带 `manual_edited: true`（useInspectorDraft.ts:61）。用中文输入法输入译文时，拼音组合串只要停留超过 400ms，就会作为「译文」写进数据库并置 `manual_edited = 1`。此后流水线重译、失败页重跑都会跳过该框（写回 SQL 的条件是 `manual_edited = 0 OR trim(translated_text) = ''`，见 `src-tauri/src/db/repo_page_status.rs:113`），留下半截拼音。
- 证据：
```ts
    clearTimer();
    timerRef.current = window.setTimeout(() => {
      void flush();
    }, 400);
  }, [flush]);
```
（对照 `src/components/workbench/RegionInspector.tsx:185-187`，受控 textarea 没有 composition 处理：）
```tsx
          value={draftTr}
          onChange={(e) => updateTranslation(e.target.value)}
          onBlur={() => void flush()}
```
- 影响：输入法用户输入稍慢 → 组合串落库；若此时切走或关闭，该框译文永久是拼音残片，并被当作人工译文保护起来不再重译。未做运行期复现，故确信度为「高」。
- 修复方向：`compositionstart` 时暂停防抖计时，`compositionend` 之后再调度。
- 验收标准：`npm run typecheck` 通过；新增测试 `ime_composition_does_not_flush_draft`——模拟 compositionstart、输入 `ni hao`、等待 500ms，断言未调用 `api.updateRegion`；compositionend 后断言只提交最终文本。
- 涉及文件：src/components/workbench/useInspectorDraft.ts、src/components/workbench/RegionInspector.tsx
- 冲突组：G8

### NM-018 · P2 · 高 · src/components/reader/useReaderState.ts:102 · `saveState`
- 维度 / 违反：C4 — 并发写覆盖竞态；W4（阅读进度按书记忆）
- 问题：`saveState` 把整份阅读状态快照直接 `await api.saveReadingState(next)` 发出，没有序号，也没有串行化。快速翻页时方向、书签、滚动进度连续变化，多个写请求并发，先发后至的话数据库里留下的是较旧的一份快照，下次打开书时阅读进度回退。
- 证据：
```tsx
  const saveState = useCallback(async (patch: Partial<ReadingStateItem>) => {
    const cur = stateRef.current;
    if (!cur || cur.book_id !== activeBookRef.current) return;
    const next: ReadingStateItem = { ...cur, ...patch };
    setState(next);
    stateRef.current = next;
    try {
      await api.saveReadingState(next);
    } catch (err) {
      onNotify('error', String(err));
    }
  }, [onNotify]);
```
- 影响：快速翻页或滚动 → 重启后进度、书签或布局模式回到更早的状态。未做运行期复现，故确信度为「高」。
- 修复方向：用递增序号，只承认最新一次写入的结果；或把保存串行化成一个队列（上一次完成后再发下一次，始终发送 `stateRef` 的最新值）。
- 验收标准：`npm run typecheck` 通过；新增测试 `reading_state_saves_are_serialized`——连续调用 `saveState` 三次并让 mock IPC 乱序完成，断言最后一次落库的参数是最终状态。
- 涉及文件：src/components/reader/useReaderState.ts
- 冲突组：G9

### NM-019 · P2 · 已确认 · src/components/settings/PromptTemplatesSection.tsx:34 · `handleAdd`
- 维度 / 违反：C2 — 错误处理契约缺失导致用户输入丢失
- 问题：SettingsPage 提供给子组件的 `onSaveTemplate`（SettingsPage.tsx:142-150）与 `onSaveHttpSecret`（:95-103）在内部 catch 后只弹通知，Promise 永远正常 resolve，不向调用方返回成败。`PromptTemplatesSection.handleAdd` 在 `await onSaveTemplate({` 之后无条件清空名称与两段 Prompt；`ModelsSection` 的 http_plugin 凭据「保存」同样在 await 后无条件清空 token 输入（`src/components/settings/ModelsSection.tsx:126-131`）。后端保存失败（模板重名触发 UNIQUE 约束、keyring 写入失败）时，用户刚输入的内容已被清空。同页的 `handleSaveProvider` 返回 boolean，`ProviderAddForm` 据此决定是否关闭表单，是正确范式。
- 证据：
```tsx
    await onSaveTemplate({
      id: null,
      name: name.trim(),
      category,
      system_prompt: sysPrompt.trim(),
      user_prompt: userPrompt.trim() || '请严格遵守术语表输出译文。',
    });
    setName('');
    setSysPrompt('');
```
- 影响：保存失败 → 表单或凭据输入被清空，需要全部重输；token 丢失后要重新去服务商控制台获取。
- 修复方向：让 `onSaveTemplate` / `onSaveHttpSecret` 返回 boolean，子组件只在返回 true 时清空。
- 验收标准：`npm run typecheck` 通过；手动验证：添加名为「日漫自然口语」的自定义模板触发重名错误，表单内容不被清空且出现错误提示。
- 涉及文件：src/pages/SettingsPage.tsx、src/components/settings/PromptTemplatesSection.tsx、src/components/settings/ModelsSection.tsx
- 冲突组：G10

### NM-020 · P2 · 已确认 · .github/workflows/ci.yml:46 · 300 行守卫步骤
- 维度 / 违反：T3 — AGENTS.md §6「单个源码文件严格控制在 300 行以内」的 CI 守卫有效性
- 问题：守卫用 `(Get-Content $f.FullName | Measure-Object -Line).Lines` 计行。PowerShell 7 的 `Measure-Object -Line` 不统计空行。本机只读实测：`src/lib/types.ts` 的 `wc -l` 为 263、measure 为 239、空行 24；`src-tauri/src/main.rs` 为 5 / 4 / 1。当前仓库所有文件的 `wc -l` 都不超过 299，尚无实际违规文件，但守卫可以靠插入空行绕过。
- 证据：
```powershell
            $lines = (Get-Content $f.FullName | Measure-Object -Line).Lines
```
- 影响：守卫口径与规范不一致，超过 300 行的文件可以用空行规避。
- 修复方向：改用 `(Get-Content $f.FullName).Count` 或 `[System.IO.File]::ReadAllLines($f.FullName).Length`（统计空行）。
- 验收标准：CI 对 `src/lib/types.ts` 输出的行数为 263；放入一个含空行共 301 行的临时文件时守卫失败。
- 涉及文件：.github/workflows/ci.yml
- 冲突组：G14

### NM-021 · P2 · 已确认 · AGENTS.md:89 · 默认打包交付口径
- 维度 / 违反：M3 — AGENTS.md §6「默认打包交付口径」
- 问题：AGENTS.md §6 规定默认打包只输出 CUDA 便携版文件夹（`src-tauri/target/release-dist/<version>/New-Manga-v2_<version>_x64_cuda_portable/`，内含 exe、`portable.flag`、运行库 DLL、`LICENSE` 与使用说明）。但仓库里除 AGENTS.md 之外，没有任何脚本、工作流或文档引用 `release-dist`；没有 ps1、bat、sh 脚本；`.github/workflows/` 只有 ci.yml 且没有打包 job。README.md §四（118-123 行）与 SETUP_WINDOWS.md §4（55 行）给出的命令是 `npx tauri build ... --bundles nsis,msi`；`tauri.conf.json` 的 `bundle.targets` 为 `"all"`；`beforeBuildCommand` 固定为 `node tools/stage_win_crt.mjs`（不带 `--cuda`）且会先清空暂存目录，CUDA 运行库必须在 `NM_CUDA_BUNDLE=1` 下随 build 触发。本机 `release-dist/` 下同时存在不带版本号的 `New-Manga-v2_x64_cuda_portable/`（内含运行数据 `data/`）与 `v0.2.0/`、`v0.1.0/`，产物结构不稳定。
- 证据：
```text
* 默认打包交付口径：除非用户明确要求「全部成果」或类似全量发布表述，否则打包时**默认仅输出 CUDA 免安装便携版文件夹**（`src-tauri/target/release-dist/<version>/New-Manga-v2_<version>_x64_cuda_portable/`，内含 `new-manga-v2.exe`、`portable.flag`、28 个运行库 DLL、`LICENSE` 与便携使用说明），不生成 CPU 包、NSIS/MSI 安装包或压缩包；仅当用户明确要求「全部成果」时，才完整输出 CPU + CUDA 的 NSIS/MSI 安装包、便携包与 `SHA256SUMS.txt`。
```
- 影响：规范定义的默认交付物无法按仓库内任何说明复现；照 README 操作会产出与规范相悖的安装包，而且 CUDA 运行库可能没有随包。
- 修复方向：新增打包脚本（例如 `tools/build_portable.ps1`：设置 `NM_CUDA_BUNDLE=1`，执行 `tauri build --no-bundle`，再组装 `release-dist/<version>/New-Manga-v2_<version>_x64_cuda_portable/` 并写入 `portable.flag`、`LICENSE`、使用说明），在 `package.json` 增加 `build:portable`；README 与 SETUP_WINDOWS 的打包章节改为以该脚本为准，NSIS / MSI 标注为「全部成果」口径。
- 验收标准：在装有 CUDA 环境的机器上运行脚本后，目标目录存在且包含 `new-manga-v2.exe`、`portable.flag`、运行库 DLL、`LICENSE`；`npm run typecheck` 与 `cargo check` 仍通过；`git status` 中不出现 `release-dist/`。
- 涉及文件：AGENTS.md、README.md、SETUP_WINDOWS.md、package.json、src-tauri/tauri.conf.json、tools/stage_win_crt.mjs（新增打包脚本）
- 冲突组：G13

### NM-022 · P2 · 已确认 · src-tauri/src/db/schema.rs:11 · `SCHEMA_SQL` 与 DB_SCHEMA.md §2
- 维度 / 违反：M3 — DB_SCHEMA.md §2「阶段 1 建表即定型」
- 问题：`DB_SCHEMA.md` 的 v1 DDL 与 `src-tauri/src/db/schema.rs` 漂移：`books.source_type` 的 CHECK 实际含 `collection`、`quick`（schema.rs:11）；实际存在 `chapters`、`tags`、`book_tags` 表，`pages.chapter_id` 列与 `idx_pages_chapter` 索引，`books.description`、`is_quick_workspace` 列；`recover_interrupted_pages` 会把 `error_stage` 置为 `'interrupted'`（`src-tauri/src/db/repo_page_status.rs:251`），不在文档枚举内。
- 证据：
```sql
  source_type        TEXT NOT NULL CHECK (source_type IN ('folder', 'zip', 'cbz', 'pdf', 'images', 'collection', 'quick')),
```
（`src-tauri/src/db/repo_page_status.rs:251`）
```sql
                 error_stage = CASE status WHEN 'detected' THEN 'ocr' ELSE COALESCE(error_stage, 'interrupted') END,
```
- 影响：以 DB_SCHEMA.md 为准的开发与审核会把合法结构当成违规，也会漏掉对真实外键级联（`pages.chapter_id` 的 `ON DELETE CASCADE`，见 NM-004）的注意。
- 修复方向：更新 DB_SCHEMA.md §2 的 DDL（补 `chapters`、`tags`、`book_tags`，新增列与索引，`source_type` 与 `error_stage` 枚举）；或在 schema.rs 顶部注明 DB_SCHEMA.md 为阶段 1 定稿、后续增量以代码为准，并列出增量清单。
- 验收标准：`grep -n "chapters\|is_quick_workspace\|interrupted" DB_SCHEMA.md` 均有命中；人工对照 schema.rs 的每条 `CREATE` 语句都能在文档中找到。
- 涉及文件：DB_SCHEMA.md
- 冲突组：G13

### NM-023 · P2 · 已确认 · tools/model-bench/output_rtdetr/bench_report.json:— · 备选检测器对拍结论
- 维度 / 违反：T4 — AGENTS.md §4「质量对拍与调优规范（开发期强制）」
- 问题：本机最近一次对拍中，主力检测器报告 `tools/model-bench/output/bench_report.json`（2026-12-06）为 `all_passed: true`（16 页全部通过，框位置平均重合度 0.9995）；备选检测器报告 `tools/model-bench/output_rtdetr/bench_report.json`（2026-12-04）为 `all_passed: false`：16 页中 7 页未通过，平均重合度 0.9551（门槛 0.95）。7 页里 5 页是框位置重合度低于 0.95（0.8868 到 0.948），4 页是框数量与参考差 1 个（多检 2 页、漏检 2 页），其中 2 页两种问题都有。README 与 SETUP_WINDOWS 把 RT-DETR-v2 列为可切换的备选。报告文件不入库（被 .gitignore 排除），无法对应到代码版本。首要疑点：`detector_rtdetr.rs:86` 把 `orig_sizes` 写成 `[tw, th]`（宽、高），而参考实现 `gen_pytorch_ref.py:216` 传给 HF 后处理的是 `(h, w)`（高、宽）；如果 ONNX 模型对这个输入的约定与 HF 一致，这里就是写反的，会造成随页面宽高比变化的位置偏移。这一点需要用对拍验证。
- 证据：
```rust
        let orig_sizes = Array2::from_shape_vec((1, 2), vec![tw as i64, th as i64])
            .map_err(|e| AppError::Validation(e.to_string()))?;
```
（参考实现 `tools/model-bench/gen_pytorch_ref.py:216`，尺寸参数的顺序是高、宽：）
```python
        res = proc.post_process_object_detection(pt_model(pixel_values=pix), target_sizes=torch.tensor([(h, w)], device=dev), threshold=conf)[0]
```
- 影响：备选检测器在黄金集上没有达标，用户按文档切换后会得到质量下降的检测结果，而且没有任何告警。
- 修复方向：**项目所有者已确认修到达标（见 7.4 第 5 项）**。建议顺序：(1) 先确认 `models/detector/rtdetr-v2/model.json` 的 `conf_threshold` 与参考实现一致（参考实现用 0.35，见 `gen_pytorch_ref.py:211`；Rust 侧的缺省值也是 0.35）。(2) 把 `orig_sizes` 改成与参考实现相同的顺序后重跑对拍，看 5 页的位置偏移是否消失；如果消失，这条疑点就坐实了。(3) 位置对齐之后再处理 4 页的框数量差异，大概率是阈值附近的框因数值微差翻转，需要逐框比对置信度。(4) 全部通过后，把结论（日期、代码版本、各指标）记录到 tools/model-bench/README.md，或入库一份摘要 JSON。在达标之前，文档中先把 RT-DETR-v2 标注为「实验性，对拍未通过」。需要带 CUDA 的开发环境和模型文件。
- 验收标准：重跑 RT-DETR 路径的 `python tools/model-bench/bench.py` 后报告为 `all_passed: true`；README 的备选说明与之一致。
- 涉及文件：tools/model-bench/README.md、README.md、SETUP_WINDOWS.md、src-tauri/src/ai/detector_rtdetr.rs
- 冲突组：G15（`detector_rtdetr.rs` 先由 G2 完成 NM-026，再由 G15 做本条的修复与重跑；文档标注与 G13 协调）

### 3.4 P3 建议（76 条）

### NM-024 · P3 · 已确认 · src-tauri/src/ai/detector_post.rs:49 · `overlap_ratio_in_bubble` / `mask_to_polygon`
- 维度 / 违反：M2 — 死代码
- 问题：这两个函数只被 tests_phase2.rs、tests_phase2_fixes.rs 引用，生产代码没有调用方（调用方搜索已做）。测试断言的是一个没有被生产路径使用的函数，容易让人误以为覆盖了 `in_bubble` 的 80% 面积规则。
- 证据：
```rust
/// 计算 text 框落入任一 bubble 框的面积占比（默认 >= 0.80 判定为 in_bubble = true）
pub fn overlap_ratio_in_bubble(text_box: &[f32; 4], bubbles: &[RawCandidate], contain_ratio: f32) -> bool {
```
- 影响：无运行时影响；测试覆盖是假象。
- 修复方向：把测试改为断言生产路径上的 `in_bubble` 判定，再删除这两个函数。
- 验收标准：`grep -rn "overlap_ratio_in_bubble\|mask_to_polygon" src-tauri/src` 无命中；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/detector_post.rs、src-tauri/src/tests_phase2.rs、src-tauri/src/tests_phase2_fixes.rs
- 冲突组：G2

### NM-025 · P3 · 已确认 · src-tauri/src/ai/detector_rfdetr.rs:126 · `RfDetrDetector::infer_tile`
- 维度 / 违反：C1 — 裸索引
- 问题：模型输出张量直接用 `labels[[0, q, c]]` 这样的下标读取，不校验 shape。`model.json` 指向维度不匹配的权重（导出时类别数或 query 数不同）时，会以索引越界 panic 结束，而不是给出「模型不兼容」的错误。同型写法在 detector_rtdetr.rs:102-110、ocr_hayai.rs:100-164。
- 证据：
```rust
        for q in 0..num_queries {
            let mut best_cls = None;
            let mut best_score = 0.0_f32;
            for (c, &thresh) in thresholds.iter().enumerate() {
                let score = sigmoid(labels[[0, q, c]]);
```
- 影响：模型与代码预期不一致 → 推理任务 panic，错误信息不可读。
- 修复方向：读取前断言张量维度（`labels.ndim() == 3`、`shape()[1] == num_queries`、`shape()[2] == thresholds.len()`），不符时返回 `AppError::Validation`。
- 验收标准：新增测试 `infer_rejects_mismatched_output_shape`——喂入形状错误的输出张量，断言返回 Validation；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/detector_rfdetr.rs、src-tauri/src/ai/detector_rtdetr.rs、src-tauri/src/ai/ocr_hayai.rs
- 冲突组：G2

### NM-026 · P3 · 已确认 · src-tauri/src/ai/detector_rtdetr.rs:59 · `RtDetrDetector::load_from_plugin`
- 维度 / 违反：C7 — 模型配置缺少上下限
- 问题：RT-DETR 的 `input_size` 取 `size.max(320)`，只有下限；两个检测器的 `tile_overlap` 没有下限（0 会让切片没有重叠，NMS 失效）；Hayai v2.5 的 `max_new_tokens` 没有上限。ocr_hayai_v27.rs:166-170 是上下限都有的正确范式。
- 证据：
```rust
            input_size: size.max(320),
```
- 影响：`model.json` 写入异常值（`input_size: 16384`、`tile_overlap: 0`、`max_new_tokens: 100000`）→ 显存暴涨、切片边界漏检，或 OCR 阶段长时间不返回。
- 修复方向：按 v2.7 的写法补齐上下限（`input_size` 320..=2048、`tile_overlap` 16..=512、`max_new_tokens` 64..=1024，具体数值参照模型卡）。
- 验收标准：新增测试 `plugin_defaults_are_clamped`——构造超范围的 `model.json`，断言加载后的值被钳制；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/detector_rtdetr.rs、src-tauri/src/ai/detector_rfdetr.rs、src-tauri/src/ai/ocr_hayai.rs
- 冲突组：G2

### NM-027 · P3 · 已确认 · src-tauri/src/ai/glossary.rs:125 · `extract_book_glossary`
- 维度 / 违反：C2 — 被丢弃的 `Result`
- 问题：术语回填时 `let _ = repo_glossary::upsert_glossary_term(` 丢弃写入结果。术语表写失败（数据库忙、约束冲突）时，LLM 已经返回的术语静默丢失，界面仍然显示提取成功。
- 证据：
```rust
            let _ = repo_glossary::upsert_glossary_term(
                &db_w,
                SaveGlossaryInput {
                    id: None,
                    book_id: Some(bid_w.clone()),
```
- 影响：部分术语没有入库且没有提示，后续翻译用不上这些术语。
- 修复方向：统计成功与失败条数，失败数大于 0 时在返回值或通知中说明；或者直接传播错误。
- 验收标准：新增测试 `glossary_extract_reports_failed_upserts`——注入会失败的写入，断言调用方拿到失败计数或错误；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/glossary.rs
- 冲突组：G12

### NM-028 · P3 · 已确认 · src-tauri/src/ai/glossary.rs:40 · `sample_lines_evenly`
- 维度 / 违反：P6、C7
- 问题：术语采样只按行数上限（240 行）抽样，没有总字符上限。对白行很长的书（条漫的大段独白）送入术语提取 Prompt 的文本量不可控，可能超出模型上下文，或者显著增加 token 成本。
- 证据：
```rust
pub(crate) fn sample_lines_evenly(page_lines: &[Vec<String>], max_lines: usize) -> Vec<String> {
    let flat: Vec<String> = page_lines.iter().flat_map(|v| v.iter().cloned()).collect();
    if flat.len() <= max_lines {
        return flat;
    }
```
- 影响：长对白的书 → 术语提取请求体过大 → 被拒或费用上升。
- 修复方向：在行数上限之外增加总字符上限（如 12000 字符），均匀采样时累积并在超限时截断。
- 验收标准：新增测试 `glossary_sampling_respects_char_budget`——构造 240 行、每行 2000 字符的输入，断言输出总字符数不超过上限；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/glossary.rs
- 冲突组：G12

### NM-029 · P3 · 已确认 · src-tauri/src/ai/translate.rs:215 · `post_chat_completion`
- 维度 / 违反：P7 — 翻译的「重试、限流」
- 问题：只有连接类错误会固定等待 400ms 重试 1 次，HTTP 429 与 5xx 没有退避重试。云端 API 限流时，整页直接判为翻译失败，需要用户手动「重跑失败页」。
- 证据：
```rust
    let (status, text) = if should_inject {
        let mut res = send_chat_once(client, &endpoint, cfg, &with_reasoning_effort(body, "off"), &secrets).await?;
        if matches!(res.0, StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) {
            res = send_chat_once(client, &endpoint, cfg, &with_reasoning_effort(body, "none"), &secrets).await?;
        }
```
- 影响：批量翻译遇到 429 → 该页失败；并发高时失败页集中出现。
- 修复方向：对 429 与 502 / 503 / 504 增加指数退避重试（如 3 次，基数 1 秒，上限 8 秒），存在 `Retry-After` 时遵循它；重试耗尽后再判失败。
- 验收标准：新增测试 `translation_retries_on_429_with_backoff`——mock 服务器前两次返回 429、第三次返回 200，断言译文写入成功且请求次数为 3；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/translate.rs
- 冲突组：G4（与 NM-006 同文件，建议由同一 agent 处理）

### NM-030 · P3 · 已确认 · src-tauri/src/ai/translate_parse.rs:17 · `value_to_trimmed_string`
- 维度 / 违反：C7 — 退化输入
- 问题：JSON 的 `Number` 与 `Bool` 被转成字符串当作译文写入。模型把某条译文输出成 `5` 或 `true` 时，界面显示的就是「5」「true」。注意 tests_audit_round3.rs:198 依赖这个行为，修复需要同步改测试。
- 证据：
```rust
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
```
- 影响：异常响应 → 译文是「true」这样的无意义内容并落库。
- 修复方向：`Bool` 视为解析失败，进入修复链；`Number` 可保留（拟声词「5」可能是合理译文，交由人工确认）。
- 验收标准：同步修改 tests_audit_round3.rs:198 的断言；新增测试 `bool_translation_is_rejected`——响应中某条为 `true`，断言该页进入修复链或置 failed，而不是写入「true」。
- 涉及文件：src-tauri/src/ai/translate_parse.rs、src-tauri/src/tests_audit_round3.rs
- 冲突组：G12

### NM-031 · P3 · 已确认 · src-tauri/src/ai/translate_parse.rs:177 · `parse_translations`（空翻译匹配分支）
- 维度 / 违反：S4 — 日志内容最小化
- 问题：日志 context 携带 `"raw_preview": raw`，即 LLM 响应的完整原文。`logging.rs:82` 对字符串值统一截断到 2000 字符，所以落盘的是响应的前 2000 字符，包含该页漫画原文与全部译文。同文件 145-148 的 `parse_json_failed` 分支只记 `raw_len`，是正确范式。
- 证据：
```rust
        crate::logging::log_error(
            "translate_parse",
            "empty_translation_match",
            &msg,
            json!({ "expected_bubbles": bubbles.len(), "raw_preview": raw }),
        );
```
- 影响：用户漫画的原文与译文片段常驻数据根的 `logs/errors.jsonl`（5MB 轮转），并可在设置页日志面板回显。数据不外发，所以列为建议。
- 修复方向：把 `raw_preview` 换成 `raw_len`，或者只记录前 200 字符的摘要。
- 验收标准：`grep -n "raw_preview" src-tauri/src/ai/translate_parse.rs` 不再出现；新增测试 `error_log_omits_translation_text`——构造空翻译响应，断言 errors.jsonl 不含原文子串。
- 涉及文件：src-tauri/src/ai/translate_parse.rs
- 冲突组：G12

### NM-032 · P3 · 已确认 · src-tauri/src/pipeline/orchestrator.rs:254 · `run_book_pages`
- 维度 / 违反：P6 — AGENTS.md §2「支持整卷汇总」
- 问题：整卷 full 模式下，术语自动提取发生在页循环之后。也就是说整卷翻译时提取出来的术语没有参与本轮翻译，只有之后重跑才用得上。
- 证据：
```rust
    let is_full_book = params.only_page_id.is_none() && params.page_indices.is_none_or(|v| v.is_empty());
    if is_full_book && !canceled && ran_any_translate {
        let g_started = Instant::now();
        let extracted = crate::pipeline::auto_glossary::maybe_auto_extract_book_glossary(
```
- 影响：首次整卷翻译时人名、术语前后不一致；「整卷汇总」的价值要到第二次运行才体现。
- 修复方向：整卷模式下，在 OCR 全部完成的汇合点先做一次术语提取，再开始翻译；至少要在界面提示「术语在本次运行后生成，重译后生效」。
- 验收标准：新增测试 `book_glossary_extracted_before_translation`——整卷模式下断言术语提取调用早于首次翻译请求；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/pipeline/orchestrator.rs
- 冲突组：G4

### NM-033 · P3 · 已确认 · src-tauri/src/pipeline/staggered.rs:128 · `run_staggered_core`
- 维度 / 违反：P9 — DB_SCHEMA.md §2.1「重试只补跑未完成分支」
- 问题：`is_translate_resume` 只在 `inpaint_status == "done"` 且 `translate_status != "done"` 时判定为「只需续译」。对「翻译完成、擦除失败」的页不识别，补擦要靠分支过滤而不是显式判定，这类页在增量重跑时可能走完整流程。
- 证据：
```rust
    let is_translate_resume = |p: &PageItem| {
        incremental
            && !p.clean_file_missing
            && p.inpaint_status == "done"
            && p.translate_status != "done"
            && matches!(p.status.as_str(), "inpainted" | "failed")
            && !matches!(p.error_stage.as_deref(), Some("detect" | "ocr"))
    };
```
- 影响：「译完成、擦失败」的页重跑时可能把已经完成的译文再翻译一遍，浪费 LLM 调用。
- 修复方向：把判定拆成两个：`needs_translate_only`（现状）与 `needs_inpaint_only`（`translate_status == "done"` 且 `inpaint_status != "done"`），各自只跑对应分支。
- 验收标准：新增测试 `incremental_rerun_only_inpaints_when_translation_done`——构造该状态的页，断言运行后没有发出翻译请求且擦除状态变为 done；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/pipeline/staggered.rs
- 冲突组：G4

### NM-034 · P3 · 已确认 · src-tauri/src/pipeline/page_stages.rs:64 · `fail_stage`
- 维度 / 违反：C2 — 被丢弃的 `Result`
- 问题：`tokio::task::spawn_blocking` 的返回值被 `let _ =` 丢弃，失败状态落盘的结果没有人处理。`mark_page_failed` 写库失败时，页面的 `status` / `error_stage` 停留在中间态，界面上看起来像卡住，日志里也没有记录。
- 证据：
```rust
    let _ = tokio::task::spawn_blocking(move || {
        if preserve_inpaint && st == "ocr" {
            mark_partial_ocr_failure(&db_c, pid, msg)
        } else {
            mark_page_failed(&db_c, pid, st, msg)
        }
    })
    .await;
```
- 影响：写库失败（例如 NM-009 的写线程失效）→ 页面状态永久停在 running。
- 修复方向：对 Err 分支调用 `crate::logging::log_error`，不要完全静默。
- 验收标准：`grep -n "let _ = tokio::task::spawn_blocking" src-tauri/src/pipeline/page_stages.rs` 无命中；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/pipeline/page_stages.rs
- 冲突组：G4（与 G3 共享该文件）

### NM-099 · P3 · 已确认 · src-tauri/src/pipeline/brush_ops.rs:170 · `commit_brush_clean_page`
- 维度 / 违反：R10 — 整页锁的检查晚于文件写入
- 问题：`commit_brush_clean_page` 先执行 `save_clean_png_atomic` 覆盖底图文件（:170），之后才在事务里读取并检查 `page_locked`（:177-183）。入口处的检查在 `load_brush_base_buffers`（brush_ops.rs:66-68），所以只有「用户绘制笔刷期间，该页在别处被锁」这个窗口会命中。命中时数据库行没有变，但磁盘上的底图文件已经被新内容覆盖，没有备份可以回滚。
- 证据：
```rust
    save_clean_png_atomic(db, book_id, page_id, clean_rgb)?;
    let clean_rel = format!("cache/clean/{book_id}/{page_id}.png");
    let pid_w = page_id.to_string();
    let abort_owned = abort_msg.to_string();
    let paths = db.paths().clone();
    db.write(move |conn| {
        let tx = conn.transaction()?;
        let cur_locked: i64 = tx
```
- 影响：并发窗口内整页锁被绕过一次，后果是该页底图被笔刷结果覆盖。
- 修复方向：把「读取 `page_locked` → 写文件 → 更新数据库行」收进同一个互斥区间；或者提交失败时把旧文件移回。
- 验收标准：新增测试 `brush_commit_does_not_write_when_page_locked`——保存前把页面置为锁定，断言底图文件字节不变且返回 Validation；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/pipeline/brush_ops.rs
- 冲突组：G1（与 NM-001 在同一函数区域，必须由同一 agent 处理）

### NM-035 · P3 · 已确认 · src-tauri/src/ai/inpaint_tiling.rs:94 · `run_tiled_inpaint`
- 维度 / 违反：C7 — 缺少输入一致性校验
- 问题：分块路径直接按 `wu` 切片 `mask.data`，不校验 mask 与 rgb 的尺寸是否一致。当前两个调用方是成对构造的，问题不可达，属于缺少防御。
- 证据：
```rust
            let mut tile_mask = Vec::with_capacity(tw * th);
            let mut has_mask = false;
            for py in y0..y1 {
                let row_off = py as usize * wu;
                let sl = &mask.data[row_off + x0 as usize..row_off + x1 as usize];
```
- 影响：将来新增的调用方传入不匹配的 mask 时会 panic。
- 修复方向：函数入口断言 `mask.data.len() == w * h`，不符时返回 Validation。
- 验收标准：新增测试 `tiled_inpaint_rejects_mismatched_mask`；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/inpaint_tiling.rs
- 冲突组：G5

### NM-036 · P3 · 已确认 · src-tauri/src/ai/idle_reaper.rs:47 · `probe_loopback_unload`
- 维度 / 违反：M2 — 死代码
- 问题：`probe_loopback_unload` 全库只有定义，没有调用方；`resolve_active_loopback_origin` 只被 tests_basalt_idle.rs 引用。调用方搜索已做。
- 证据：
```rust
/// 向本机回环推理服务发一次卸载探测（由 vram_reclaim 统一兼容 Basalt /v1/unload 与 Ollama keep_alive=0）
pub async fn probe_loopback_unload(origin: &str) {
    let _ = crate::ai::vram_reclaim::unload_loopback_llm(origin, None).await;
}
```
- 影响：没有运行时影响；会让维护者误以为存在一条独立的卸载探测路径。
- 修复方向：删除 `probe_loopback_unload`；`resolve_active_loopback_origin` 如果只为测试服务，移进测试模块或加 `#[cfg(test)]`。
- 验收标准：`grep -rn "probe_loopback_unload" src-tauri/src` 无命中；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/idle_reaper.rs、src-tauri/src/tests_basalt_idle.rs
- 冲突组：G5

### NM-037 · P3 · 已确认 · src-tauri/src/db/repo_books.rs:281 · 缓存删除 `delete_book` 等三处
- 维度 / 违反：C2 — 被吞掉的删除错误与状态不一致
- 问题：三处缓存删除都用 `let _ = std::fs::remove_dir_all(` 或 `let _ = std::fs::remove_file(abs);` 吞掉错误（`src-tauri/src/db/repo_books.rs:281-286`、`src-tauri/src/db/repo_books_meta.rs:188-193`、`src-tauri/src/db/repo_chapters.rs:252-258`）。失败时（文件被占用、权限不足）缓存残留在磁盘上，没有人知道。另外 `delete_chapter` 是「读出路径、删行、删文件」三段式，读与删之间与流水线擦除并发时会留下孤儿底图文件。
- 证据：
```rust
    if cache_dir.exists() {
        let _ = std::fs::remove_dir_all(cache_dir);
    }
    if thumb_dir.exists() {
        let _ = std::fs::remove_dir_all(thumb_dir);
    }
```
- 影响：缓存目录持续增长；残留文件不会被任何路径清理（启动清理只扫 export-staging）。
- 修复方向：删除失败时写入 errors.jsonl（路径与错误）；确认 `delete_chapter` 的 `lock_source_commit` 覆盖到文件删除步骤。
- 验收标准：`grep -n "let _ = std::fs::remove" src-tauri/src/db/` 无命中，或者每一处都有日志；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/db/repo_books.rs、src-tauri/src/db/repo_books_meta.rs、src-tauri/src/db/repo_chapters.rs
- 冲突组：G3

### NM-038 · P3 · 高 · src-tauri/src/db/repo_books_meta.rs:129 · `get_or_create_quick_workspace`
- 维度 / 违反：C3 — 读后写竞态
- 问题：先 `db.read` 查询是否已有快速工作区，再 `db.write` 插入。两个并发调用（启动时的 `openQuickWorkspace` 与拖拽导入同时触发）都读到「不存在」，于是插入两行 `is_quick_workspace = 1`。后续查询 `ORDER BY created_at ASC LIMIT 1` 只取最早一行，另一行成了进不去的幽灵书。未做并发复现，故确信度为「高」。
- 证据：
```rust
    let existing: Option<String> = db.read(|conn| {
        conn.query_row(
            "SELECT id FROM books WHERE is_quick_workspace = 1 ORDER BY created_at ASC LIMIT 1",
```
- 影响：并发触发 → 书架里多出一本无法通过「快速工作区」入口到达的书。
- 修复方向：把查询与插入放进同一个 `db.write` 事务（`INSERT ... WHERE NOT EXISTS`，或先查后插但在同一写事务内）。
- 验收标准：新增测试 `quick_workspace_created_once_under_concurrency`——两个线程同时调用，断言 `is_quick_workspace = 1` 的行数为 1；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/db/repo_books_meta.rs
- 冲突组：G3

### NM-039 · P3 · 已确认 · src-tauri/src/db/repo_settings.rs:19 · `get_all_settings`
- 维度 / 违反：C2、C7
- 问题：对解析失败的设置项（`if let Ok(parsed) = serde_json::from_str` 不成立的那些）静默跳过。某条设置的 JSON 损坏后，读取方看到的是「没有这项设置」并回落默认值，界面显示的默认值与用户之前保存的值不同，却没有任何提示。
- 证据：
```rust
        for item in rows {
            let (k, v) = item?;
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&v) {
                map.insert(k, parsed);
            }
        }
```
- 影响：设置项损坏 → 相关功能静默使用默认值，排查困难。
- 修复方向：解析失败时记录一条 `log_error`（键名与错误，不记值）。
- 验收标准：新增测试 `corrupt_setting_is_logged`——写入非法 JSON 后调用，断言 errors.jsonl 中出现该键名；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/db/repo_settings.rs
- 冲突组：G3

### NM-040 · P3 · 待验证 · src-tauri/src/db/source_guard.rs:254 · `is_network_path`
- 维度 / 违反：R9 — 来源守卫对网络路径的处理
- 问题：`is_network_path` 只识别 UNC 前缀（`\\server\share`）。映射网络驱动器（`Z:\` 指向共享）在路径形态上是普通盘符，不会被识别为网络路径，因此不受「离线时跳过」的保护。没有在映射盘环境下验证过，故确信度为「待验证」。
- 证据：
```rust
fn is_network_path(p: &Path) -> bool {
    use std::path::Prefix;
    matches!(
        p.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}
```
- 影响：若成立，书架里有映射盘上的书时，断网后启动时的来源核对会去访问不可用的路径，可能长时间阻塞或报错。
- 验证步骤：把一个共享映射为 `Z:` 并导入其中一本书，断开共享后启动应用，观察启动是否卡顿或出现错误。
- 修复方向：Windows 上对非 UNC 盘符调用 `GetDriveTypeW`（或 `canonicalize` 后看是否变成 UNC）识别 `DRIVE_REMOTE`。
- 验收标准：上述验证步骤中，映射盘的书与 UNC 路径的书行为一致（都被跳过并提示）；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/db/source_guard.rs
- 冲突组：G3

### NM-041 · P3 · 已确认 · src-tauri/src/media/thumb.rs:29 · `read_or_create_page_thumb`
- 维度 / 违反：C4 — 缓存失效
- 问题：缩略图路由命中缓存文件就返回，URL 没有版本戳，响应头是 `public, max-age=3600`。缩略图如果因为缓存损坏被重新生成，WebView 最长要一小时才刷新。
- 证据：
```rust
    let dest = db.paths().checked_thumb_target(&book_id, page_id)?;
    if dest.is_file() {
        if let Ok(file) = File::open(&dest) {
            if let Ok(bytes) = read_bounded_bytes(file, THUMB_MAX_BYTES) {
                if image::guess_format(&bytes).is_ok_and(|f| f == ImageFormat::Jpeg) {
                    return Ok(MediaPayload { bytes, mime: "image/jpeg" });
                }
            }
        }
    }
```
- 影响：缩略图异常后长时间不恢复；影响很轻。
- 修复方向：URL 加 `?v={updated_at}` 或文件 mtime，与 `clean?v=` 保持一致。
- 验收标准：`src/lib/tauri.ts` 中缩略图 URL 的构造带版本参数；`npm run typecheck` 通过。
- 涉及文件：src-tauri/src/media/thumb.rs、src-tauri/src/media/protocol.rs、src/lib/tauri.ts
- 冲突组：G6

### NM-042 · P3 · 已确认 · src-tauri/src/media/reader.rs:157 · `read_pdf_page_image`
- 维度 / 违反：C7 — 退化输入静默回退
- 问题：解析 `page:NN` 失败时 `unwrap_or(1)`，静默返回第 1 页的图像。`rel_path` 损坏时，用户在第 N 页看到的会是封面，而且没有任何提示。
- 证据：
```rust
fn read_pdf_page_image(pdf_path: &str, rel_path: &str) -> AppResult<MediaPayload> {
    let page_num: u32 = rel_path
        .strip_prefix("page:")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
```
- 影响：数据损坏时静默显示错误的页面，很隐蔽。
- 修复方向：解析失败返回 `AppError::Validation`（由协议层转成错误响应）。
- 验收标准：新增测试 `pdf_page_bad_rel_path_is_error`；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/media/reader.rs
- 冲突组：G6

### NM-043 · P3 · 已确认 · src-tauri/src/media/importer_scan.rs:102 · `scan_images_source` 等三处
- 维度 / 违反：M2 — 重复逻辑
- 问题：文件夹、多图、压缩包三套扫描逻辑（importer.rs 与 importer_scan.rs 中三对函数）各自实现「过滤支持的扩展名、规范化路径、`natord` 排序、去重」。调用方搜索已做，各有调用方，不是死代码。NM-013 的修复必须改两处，漏改一处会让两种导入方式行为不一致。
- 证据：
```rust
fn scan_images_source(db: &DbManager, image_paths: &[PathBuf]) -> AppResult<(String, String, Vec<NewPageInput>)> {
    let mut valid: Vec<String> = image_paths
        .iter()
        .filter(|p| p.is_file() && is_supported_image(p))
        .map(|p| normalize_path_str(p))
        .collect();
    if valid.is_empty() {
        return Err(AppError::Validation("未选择有效的图片文件".to_string()));
    }
    valid.sort_by(|a, b| natord::compare(a, b));
    valid.dedup();
```
- 影响：维护成本和行为漂移的风险。
- 修复方向：抽出统一的「收集、修名、排序、去重」函数，三处调用。
- 验收标准：重构后现有导入测试全部通过；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/media/importer.rs、src-tauri/src/media/importer_scan.rs
- 冲突组：G6

### NM-044 · P3 · 已确认 · src-tauri/src/media/importer.rs:263 · `collect_images_recursive`
- 维度 / 违反：S5、C7 — 导入规模上限
- 问题：递归收集图片时深度上限 32 与符号链接去重都有，但文件总数没有上限；压缩包导入对条目数也没有上限。误选一个包含数十万张图的目录会长时间无响应，并建出巨大的 `pages` 表。
- 证据：
```rust
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(canon) = fs::canonicalize(&path) {
                if visited.insert(canon) {
                    collect_images_recursive(&path, depth + 1, visited, out)?;
                }
            }
        } else if path.is_file() && is_supported_image(&path) {
            out.push(path);
        }
    }
```
- 影响：误操作 → 导入卡住数小时，中途取消后留下半截书籍。
- 修复方向：设置单次导入的文件数上限（如 20000），超过时返回 Validation 并提示；或者先扫描计数、向用户确认后再导入。
- 验收标准：新增测试 `import_rejects_oversized_folder`；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/media/importer.rs、src-tauri/src/media/importer_scan.rs
- 冲突组：G6

### NM-045 · P3 · 高 · src-tauri/src/media/fonts.rs:98 · `collect_dir_fonts`
- 维度 / 违反：R8 邻近 — 字体族名解析
- 问题：未提交改动把系统字体族名改为取 nameID=16（首选族名），font_meta.rs:89 的评分也给 `nid == 16` 加 20 分。同一族名的多个字重变体在 nameID=16 下族名相同，会塌缩成一个，前端按 family 选字体时可能无法区分字重。需要真机字体集验证，故确信度为「高」。
- 证据：
```rust
        let name = if source == "system" {
            crate::media::font_meta::read_font_family_name(&path).unwrap_or(stem)
        } else {
            stem
        };
```
- 影响：若成立，工作台与导出的字重选择变少，已保存的 `font_family` 可能解析到错误的字重。
- 修复方向：族名用 nameID=16，同时保留 nameID=2（子族名）用于区分字重；`FontItem` 增加显示名（族名加子族名）。
- 验收标准：在装有同一字体多字重的机器上运行 `list_fonts`，断言各字重都能被单独列出；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/media/font_meta.rs、src-tauri/src/media/fonts.rs、src/lib/fontFamily.ts
- 冲突组：G6

### NM-046 · P3 · 已确认 · src-tauri/src/media/thumb.rs:44 · 解码入口 `image::load_from_memory`（三处）
- 维度 / 违反：C7 — 解码无上限
- 问题：thumb.rs:44、pdf_raster.rs:185、reader.rs 三处 `image::load_from_memory` 没有设置 `image::Limits`。导入通道有 128MP 预检，但直接请求 `nm://` 路由或读取缩略图源图时不经过该预检，一张声明尺寸极大的图可以在解码时申请大量内存。
- 证据：
```rust
    let raw = read_page_raw(db, page_id)?;
    if raw.mime == "image/svg+xml" {
        return Ok(raw);
    }

    let decoded = image::load_from_memory(&raw.bytes)
        .map_err(|e| AppError::Validation(format!("缩略图原图解码失败: {e}")))?;
```
- 影响：畸形图片文件 → 解码内存暴涨。
- 修复方向：统一使用带 `Limits { max_image_width, max_image_height, max_alloc }` 的 `ImageReader` 解码，上限与导入通道的 128MP 一致。
- 验收标准：`grep -n "load_from_memory" src-tauri/src/media/` 无命中，或者全部替换为带 Limits 的解码；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/media/thumb.rs、src-tauri/src/media/pdf_raster.rs、src-tauri/src/media/reader.rs
- 冲突组：G6

### NM-047 · P3 · 已确认 · src-tauri/src/commands/pipeline.rs:33 · `snapshot_registry`
- 维度 / 违反：C3 — async 上下文中的阻塞 IO
- 问题：`model_registry` 为空时（应用启动后、后台扫描完成前），`snapshot_registry` 直接同步调用 `scan_models_dir`，后者对每个权重文件做 SHA-256（首次没有缓存，registry.rs:187）。它被 `execute_pipeline_run`、`re_inpaint_region`、`ocr_single_region`、`retranslate_region`、`inpaint_clean_brush` 等 async command 在 await 之前调用；commands/export.rs:61 的 `append_export_page` 也有一处。同目录的 `scan_models` command（settings.rs:69）正确地用了 `spawn_blocking`。同型写法：page_runner.rs:198-202 在 async 上下文同步调用 `render_numbered_boxes`。
- 证据：
```rust
    // 后台扫描尚未完成时兜底按需扫描一次，确保启动后立即可用
    let scanned = scan_models_dir(&state.db.paths().models_dir)?;
    if let Ok(mut w) = state.model_registry.write() {
        *w = scanned.clone();
    }
    Ok(scanned)
}
```
- 影响：启动后立即操作 → 数百 MB 到数 GB 权重的哈希在 tokio worker 线程上执行数秒，并与 setup 时启动的后台扫描重复做一遍。
- 修复方向：把兜底扫描移入 `tauri::async_runtime::spawn_blocking` 并 await；`render_numbered_boxes` 同样处理。
- 验收标准：`src-tauri/src/commands/` 下对 `scan_models_dir(` 的每一处调用都在 `spawn_blocking` 内；`cargo check --manifest-path src-tauri/Cargo.toml --all-targets` 通过。
- 涉及文件：src-tauri/src/commands/pipeline.rs、src-tauri/src/commands/export.rs、src-tauri/src/pipeline/page_runner.rs
- 冲突组：G7（与 G4 共享 commands/pipeline.rs 与 page_runner.rs）

### NM-048 · P3 · 已确认 · src-tauri/src/export/archive.rs:34 · `tmp_sibling`
- 维度 / 违反：W5 — AGENTS.md §3 导出「经 `export-staging` 提交」
- 问题：成品的临时文件写在**目标目录**（archive.rs:34-36；quick_file.rs:69 同理），不在 `export-staging`。(a) 写成品期间崩溃 → 目标目录残留 `*.tmp.<uuid>`，而启动清理只扫 export-staging（export_fs.rs:277-291）；(b) `rename(dest→bak)` 与 `rename(tmp→dest)` 之间崩溃 → 目标文件被改名隐藏；(c) 回滚 `rename(&bak, dest)` 失败被 `let _` 吞掉（export_fs.rs:264），备份位置不告知用户。(b)(c) 是微秒级窗口或双重故障，(a) 是无害残留，所以定为 P3。
- 证据：
```rust
fn tmp_sibling(output_path: &Path, kind: &str) -> PathBuf {
    output_path.with_extension(format!("{kind}.tmp.{}", Uuid::new_v4()))
}
```
- 影响：崩溃后目标目录可能出现残留临时文件，或者用户原有的文件以 `.nmv2-bak-*` 的名字留在原地。
- 修复方向：**不能**把成品临时文件移回 export-staging——数据根通常在系统盘，用户经常导出到其他盘，Windows 上跨卷 `fs::rename` 必然失败。可行做法：回滚失败时把备份文件路径写进返回给用户的错误信息；提交成功后保留 `.nmv2-bak-*` 到下次导出，或者让启动清理按「目标目录中的 `*.nmv2-bak-*`」处理；在文档中说明目标目录可能出现 `*.tmp.<uuid>` 残留。
- 验收标准：手动制造回滚失败（占用目标文件），断言错误信息里包含备份文件路径；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/export/archive.rs、src-tauri/src/export/export_fs.rs、src-tauri/src/export/quick_file.rs
- 冲突组：G7

### NM-049 · P3 · 已确认 · src-tauri/src/export/export_fs.rs:249 · `safe_replace_file`
- 维度 / 违反：W5 —「不静默覆盖目标位置的已有文件」
- 问题：`safe_replace_file` 对已存在的目标文件执行「备份、替换、删备份」，自身不做任何覆盖确认。防覆盖完全依赖系统保存对话框（前端 ExportBookModal.tsx:87 用 `save()` 对话框，Windows 的保存对话框默认带覆盖提示）。剩下的是「对话框确认之后到提交之前（可能长达数分钟）目标被第三方创建」这个窗口。
- 证据：
```rust
pub fn safe_replace_file(tmp_path: &Path, dest: &Path) -> AppResult<()> {
    let backup_path = if dest.exists() {
        let fname = dest.file_name().and_then(|s| s.to_str()).unwrap_or("export");
        let bak = dest.with_file_name(format!(".{fname}.nmv2-bak-{}", Uuid::new_v4()));
        if let Err(err) = fs::rename(dest, &bak) {
```
- 影响：只有在这个窗口内才可能覆盖第三方新建的文件；正常使用下用户已经确认过覆盖。
- 修复方向：`begin_export_session` 时记录目标路径与当时目标文件的状态（是否存在、mtime），提交时如果目标文件是会话开始后新建或被修改的，拒绝覆盖并提示另存。
- 验收标准：新增测试 `export_refuses_target_created_after_begin`——begin 之后创建目标文件，finalize 断言返回错误且该文件内容不变；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/export/export_fs.rs、src-tauri/src/export/types.rs、src-tauri/src/export/session.rs
- 冲突组：G7

### NM-050 · P3 · 已确认 · src-tauri/src/export/session.rs:63 · `begin_inner`
- 维度 / 违反：W5 —「取消或失败后清理暂存」、C2
- 问题：创建暂存目录之后 `fs::write(tmp_dir.join(".owner"), &sid)?`，写失败时 `?` 提前返回：目录已经建出来，却因为没有 `.owner` 而不满足清理校验，永远不会被 `cleanup_stale_export_dirs` 回收；运行期也没有孤儿会话的回收。
- 证据：
```rust
        let tmp_dir = staging.join(format!("nmv2-export-{sid}"));
        fs::create_dir(&tmp_dir)?;
        fs::write(tmp_dir.join(".owner"), &sid)?;
```
- 影响：极少数失败路径下 export-staging 残留空目录。
- 修复方向：`.owner` 写失败时删除刚建的目录再返回错误。
- 验收标准：新增测试 `export_begin_cleans_dir_on_owner_write_failure`（让 `.owner` 路径不可写）；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/export/session.rs、src-tauri/src/export/export_fs.rs
- 冲突组：G7

### NM-051 · P3 · 已确认 · src-tauri/src/export/pdf_builder.rs:164 · `build_searchable_pdf`
- 维度 / 违反：M2 — 死代码
- 问题：`build_searchable_pdf` 全库只有定义。生产链路走 archive.rs:54 的 `build_searchable_pdf_to_file`，只有 tests_final_audit_r6_font.rs:159 调用它。调用方搜索已做。
- 证据：
```rust
pub fn build_searchable_pdf(pages: &[PdfPageSource], output_path: &Path, include_text: bool) -> AppResult<()> {
    let tmp_path = output_path.with_extension(format!("pdf.tmp.{}", Uuid::new_v4()));
    if let Err(e) = build_searchable_pdf_to_file(pages, &tmp_path, include_text) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    safe_replace_file(&tmp_path, output_path)
```
- 影响：没有运行时影响；它内含的「临时文件加 `safe_replace_file`」提交逻辑与 session.rs 的提交逻辑重复，修改提交语义时容易漏改。
- 修复方向：删除该函数，测试改调 `build_searchable_pdf_to_file`。
- 验收标准：`grep -rn "build_searchable_pdf(" src-tauri/src` 只剩 `_to_file` 版本；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/export/pdf_builder.rs、src-tauri/src/tests_final_audit_r6_font.rs
- 冲突组：G7

### NM-052 · P3 · 已确认 · src-tauri/src/commands/export.rs:171 · `write_exported_file_bytes` 等三个 command
- 维度 / 违反：S1 — command 中前端不应拥有的能力（纵深防御）
- 问题：三个 command 接受前端传入的任意文件系统路径：`write_exported_file_bytes`（`x-output-path` 头）、`write_exported_text_file`（`output_path`）、`read_import_text_file`（`input_path`）。写路径有 `validate_export_output_path` 的原件保护，读路径限制 `.json` / `.txt` 且不超过 32MB；当前没有发现脚本注入点（没有 `dangerouslySetInnerHTML` / `eval`，CSP 为 `script-src 'self'`）。
- 证据：
```rust
    let raw_path = read_header(&request, "x-output-path")?;
    let output_path = PathBuf::from(percent_decode_header_path(&raw_path)?);
    let bytes = match request.body() {
        InvokeBody::Raw(raw) => raw.clone(),
```
- 影响：如果前端出现脚本注入，攻击面会包含「读取任意 `.json` / `.txt` 文件的内容」与「向任意非受保护路径写文件」。
- 修复方向：由 Rust 侧在保存对话框返回后记录「已授权的路径令牌」，command 只接受令牌；或者把三个 command 并入导出会话，由会话持有目标路径。
- 验收标准：`src-tauri/src/commands/export.rs` 不再有直接接收路径字符串的入参；`cargo check --manifest-path src-tauri/Cargo.toml --all-targets` 通过。
- 涉及文件：src-tauri/src/commands/export.rs、src/lib/tauri.ts
- 冲突组：G7

### NM-053 · P3 · 已确认 · src/components/workbench/RegionListPanel.tsx:46 · 多选「合并 / 删除」按钮
- 维度 / 违反：R10（前端侧一致性）
- 问题：多选路径的「合并 / 删除」按钮只检查 `pageLocked`，不检查所选框的 `translation_locked` / `inpaint_locked` / `region_locked`。键盘 Delete（useRegionEdits.ts:229-236）、单框删除、画布右键菜单都有三锁前置拦截。点击后由后端 `delete_regions`（repo_workbench.rs:185-196）或 `merge_regions`（:217-234）在事务内拒绝并回滚，不会静默覆盖，只是多了一次必然失败的交互。RegionInspector.tsx:85-92、CanvasContextMenu.tsx:147-157、WorkbenchEditBar.tsx:122 是同样的写法。
- 证据：
```tsx
            <Button size="sm" variant="primary" disabled={pageLocked} onClick={onMergeSelected}>
              <Merge className="h-3 w-3" />
              合并
            </Button>
            <Button size="sm" variant="danger" disabled={pageLocked} onClick={onDeleteSelected}>
              <Trash2 className="h-3 w-3" />
            </Button>
```
- 影响：交互不一致，用户点了才知道不行。
- 修复方向：按钮的 `disabled` 计算加入三锁检查，或者在 `handleDeleteRegions` / `handleMergeSelected` 入口复用键盘路径的检查与提示。
- 验收标准：选中含锁定框的多选时按钮禁用；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/RegionListPanel.tsx、src/components/workbench/RegionInspector.tsx、src/components/workbench/CanvasContextMenu.tsx、src/components/workbench/WorkbenchEditBar.tsx
- 冲突组：G8

### NM-054 · P3 · 已确认 · src/components/workbench/useRegionEdits.ts:104 · `drainRegionUpdates`
- 维度 / 违反：C2 — 保存失败连带丢失未保存修改
- 问题：单框保存失败时 `pendingUpdatesRef.current.clear()` 丢弃全部排队草稿，只弹一次错误。多个框排队保存、其中一个失败（例如乐观锁冲突）时，其余框未保存的修改也被丢掉。
- 证据：
```ts
    } catch (err) {
      pendingUpdatesRef.current.clear();
      notify('error', String(err));
    } finally {
```
- 影响：快速连续编辑多个框时，一次失败会连带丢失其他框的未保存修改。
- 修复方向：失败的条目保留在队列中（或回写到草稿），只移除成功项；提示中说明是哪个框失败。
- 验收标准：新增测试 `drain_keeps_failed_updates`——两次排队、第一次 reject，断言第二次仍被提交或保留；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/useRegionEdits.ts、src/components/workbench/useInspectorDraft.ts
- 冲突组：G8

### NM-055 · P3 · 已确认 · src/components/workbench/useWorkbenchState.ts:51 · `setActivePageIdx`
- 维度 / 违反：C2、交互反馈
- 问题：翻页等操作在 `currentActivity()` 是 `saving` 或 `region` 时直接 return，没有任何提示。用户点了翻页没有反应，也不知道原因。
- 证据：
```tsx
    void (async () => {
      await flushInspectorRef.current?.();
      if (currentActivity() === 'saving' || currentActivity() === 'region') return;
      setLiveRegionOverride(null);
      changePage(idx);
      setRetry((n) => n + 1);
    })();
```
- 影响：保存进行中（通常很短）翻页没有响应。
- 修复方向：改为 `await whenIdle()` 后继续（模块已经提供了 `whenIdle`），不要丢弃操作。
- 验收标准：手动验证保存进行中点击翻页，保存完成后页面切换；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/useWorkbenchState.ts、src/components/workbench/useRegionEdits.ts
- 冲突组：G8

### NM-056 · P3 · 已确认 · src/components/workbench/IssueMarkersPanel.tsx:52 · `submitIssue`
- 维度 / 违反：C2 — 未等待的异步操作
- 问题：`submitIssue` 调用 `onCreateIssue(...)`（返回 Promise）但没有 await，随即 `setNote('')` 清空备注。创建失败时，用户输入的备注已经没了。
- 证据：
```tsx
  const submitIssue = () => {
    onCreateIssue({
      kind,
      note: note.trim() || `${KIND_LABELS[kind]}待核查`,
      posX: pendingPin ? pendingPin.posX : null,
      posY: pendingPin ? pendingPin.posY : null,
      regionId: pendingPin?.regionId ?? null,
    });
    setNote('');
  };
```
- 影响：打点创建失败 → 备注丢失。
- 修复方向：`await onCreateIssue(...)` 成功后再清空。
- 验收标准：模拟创建失败，断言备注仍在输入框；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/IssueMarkersPanel.tsx、src/components/workbench/useWorkbenchIssues.ts
- 冲突组：G8

### NM-057 · P3 · 待验证 · src/components/workbench/PageTextCanvasLayer.tsx:46 · `PageTextCanvasLayer`
- 维度 / 违反：W6 — AGENTS.md §3「60fps 缩放画布」
- 问题：绘制 effect 依赖 `regions`，拖动单个框时 `regions` 每帧都变，整页重新排版绘制；也没有监听 `devicePixelRatio` 的变化（把窗口拖到缩放比例不同的显示器上时，画布会模糊或错位）。框数量多（上百个）时是否掉帧需要运行期测量，故确信度为「待验证」。
- 证据：
```tsx
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(canvas.width / safeW, 0, 0, canvas.height / safeH, 0, 0);
    ctx.clearRect(0, 0, safeW, safeH);
    if (!visible || regions.length === 0) return;
    drawPageRegionsOnCanvas(ctx, regions, safeW, safeH, fonts, undefined, typesetPolicy);
  }, [regions, safeW, safeH, renderScale, fonts, visible, fontVer, typesetPolicy]);
```
- 影响：密集页拖动可能卡顿；跨屏拖动窗口后清晰度异常。
- 验证步骤：打开一个有 150 个以上气泡的页面，拖动其中一个框，用 Performance 面板观察帧率；把窗口从 100% 缩放的屏幕拖到 150% 缩放的屏幕，观察文字层是否模糊。
- 修复方向：拖动中只重绘被拖动的框（单独的 overlay canvas）；用 `matchMedia('(resolution: ...px)')` 监听 DPR 变化后重设画布尺寸。
- 验收标准：上述场景下拖动帧率不低于 50fps，跨屏后文字清晰；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/PageTextCanvasLayer.tsx、src/components/workbench/useCanvasStageDrag.ts
- 冲突组：G8

### NM-058 · P3 · 已确认 · src/components/workbench/TextExchangeModal.tsx:58 · `loadAllRegions`
- 维度 / 违反：C4、性能
- 问题：文本交换弹窗打开时，用 `Promise.all` 对整书每一页同时发 `listPageRegions` IPC，没有并发上限。几百页的书会瞬间产生几百个并发请求。
- 证据：
```tsx
  const loadAllRegions = async () => {
    const map = new Map<string, RegionItem[]>();
    const lists = await Promise.all(pages.map((p) => api.listPageRegions(p.id)));
    pages.forEach((p, idx) => map.set(p.id, lists[idx] ?? []));
    return map;
  };
```
- 影响：大书打开文本交换时界面短暂卡顿。
- 修复方向：分批（每批 8 到 16 页）顺序加载，或者新增一个按书批量读取的 command。
- 验收标准：对 300 页的书打开弹窗，IPC 并发峰值不超过设定上限；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/TextExchangeModal.tsx
- 冲突组：G8

### NM-059 · P3 · 已确认 · src/components/workbench/usePageHistory.ts:24 · `usePageHistory`
- 维度 / 违反：W1、C4
- 问题：撤销快照 `Map<pageId, PageHistoryEntry>` 每页最多 50 步（`MAX_HISTORY_STEPS`），但没有跨页总量上限。逐页翻着一本 300 页的书边改边看，每页留下几步快照，内存占用随翻过的页数线性增长。
- 证据：
```ts
  const mapRef = useRef<Map<string, PageHistoryEntry>>(new Map());
  const [, setVersion] = useState(0);
```
```ts
    entry.past.push(cloneRegions(prevRegions));
    if (entry.past.length > MAX_HISTORY_STEPS) entry.past.shift();
```
- 影响：长会话内存持续增长（每一步都是一份 regions 深拷贝）。
- 修复方向：只保留最近 N 页（如 20 页）的历史，其余页出栈时丢弃。
- 验收标准：翻过 50 页后断言 Map 的键数不超过上限；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/usePageHistory.ts
- 冲突组：G8

### NM-060 · P3 · 已确认 · src/components/workbench/TextExchangeModal.tsx:114 · `handleConfirmImport`
- 维度 / 违反：C2 — 部分失败后中断
- 问题：跨页导入在 `for ... of plan.plan.pageUpdates` 循环里逐页 `await api.syncPageRegionsSnapshot(` 写入，任一页失败即抛出并中断，循环后面的页不再处理；已成功的页与未处理的页混在一起，提示里也没有区分。
- 证据：
```tsx
      for (const [pageId, updates] of plan.plan.pageUpdates.entries()) {
        const page = pages.find((p) => p.id === pageId);
        const orig = plan.regionsByPage.get(pageId);
        if (!page || !orig) continue;
        const links = issues.filter((m) => m.page_id === pageId).map(({ id, region_id }) => ({ id, region_id }));
        const nextRegions = orig.map((r) => {
          const nextTxt = updates.get(r.id);
          return nextTxt === undefined ? r : { ...r, translated_text: nextTxt, manual_edited: true };
        });
        await api.syncPageRegionsSnapshot(pageId, page.updated_at, nextRegions, orig, links, links);
```
- 影响：中途失败 → 部分页已导入、其余页未导入，用户要自己找出哪些页没有导。
- 修复方向：逐页 try / catch，汇总成功与失败页清单后再提示。
- 验收标准：模拟第二页失败，断言其余页仍被处理且提示列出失败页；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/TextExchangeModal.tsx
- 冲突组：G8

### NM-061 · P3 · 已确认 · src/components/workbench/useWorkbenchState.ts:157 · `pipeline:progress` 监听
- 维度 / 违反：C6 — 进度事件未节流
- 问题：`pipeline:progress` 的每个事件都 `setProgressText(ev.payload.message)`，触发一次 React 渲染。Rust 侧是每页、每步的粒度，长卷运行时事件很频繁；进度面板又有自己的定时器刷新，形成重复渲染。
- 证据：
```tsx
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      setProgressText(ev.payload.message);
      progressCtrl.handleEvent(ev.payload);
      const isEnd = ev.payload.stage === 'finished' || ev.payload.stage === 'canceled';
```
- 影响：长卷运行时界面主线程负担增加，表现为轻微掉帧。
- 修复方向：用 ref 保存最新消息，配合 `requestAnimationFrame` 或 100ms 节流后再 `setState`。
- 验收标准：运行 200 页流水线时用 React Profiler 观察，该组件的渲染次数明显下降；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/useWorkbenchState.ts、src/components/workbench/usePipelineProgress.ts
- 冲突组：G8

### NM-062 · P3 · 待验证 · src/components/workbench/useCanvasStageDrag.ts:131 · `onStagePointerUp`
- 维度 / 违反：C4 — 过期的闭包 state
- 问题：`onStagePointerUp` 中读取的 `drawBox` 是渲染闭包里的 state。如果 pointermove 的 `setDrawBox` 触发的重渲染晚于 pointerup 到达（高频移动后立刻松开），读到的可能是更早一帧的框。能否实际触发取决于浏览器事件与渲染时序，故确信度为「待验证」。
- 证据：
```tsx
    if (d.kind === 'draw') {
      const box = drawBox;
      setDrawBox(null);
      if (box && box[2] >= 0.01 && box[3] >= 0.01) onCreateRegionBox(box);
      return;
    }
```
- 影响：若成立，快速拖框后立刻松开时，生成的框比用户看到的小一圈。
- 验证步骤：在画布上快速拖出一个框并立即松开，重复 20 次，对比生成的框与松开瞬间的视觉框是否一致。
- 修复方向：拖动过程中用 ref 同步记录最新的框，pointerup 读取 ref。
- 验收标准：上述步骤中生成的框与视觉框一致；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/useCanvasStageDrag.ts
- 冲突组：G8

### NM-063 · P3 · 已确认 · src/components/workbench/WorkbenchCanvasStage.tsx:91 · `onContextMenu`
- 维度 / 违反：W6 — 命中检测口径不一致
- 问题：画布右键菜单的命中检测用原始 `bbox_x/y/w/h` 判断点是否在框内，没有使用 `resolveEffectiveBoxPx`（考虑 `boxPadding` 的等效包围盒）。点击选中、拖拽等其他命中路径用的是等效框，于是在框的边缘区域右键选不中，而左键能选中。
- 证据：
```tsx
        const hit = regions.find((r) => nx >= r.bbox_x && nx <= r.bbox_x + r.bbox_w && ny >= r.bbox_y && ny <= r.bbox_y + r.bbox_h) ?? null;
```
- 影响：右键选框的手感与左键不一致，边缘区域右键落空。
- 修复方向：改用与点击选中相同的 `resolveEffectiveBoxPx` 做命中判断。
- 验收标准：在框边缘的 padding 区域右键，断言命中的框与左键点击相同；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/WorkbenchCanvasStage.tsx、src/components/workbench/useCanvasStageDrag.ts
- 冲突组：G8

### NM-064 · P3 · 已确认 · src/components/workbench/useRegionEdits.ts:63 · 撤销自愈的错误判断
- 维度 / 违反：C5 — IPC 错误以中文文案耦合
- 问题：撤销自愈逻辑用正则匹配后端的中文错误文案 `/历史已失效|打点已变更/` 来判断是否需要放弃撤销并重新加载。后端只要改一个字（repo_workbench_sync.rs:147 的错误文本），前端的撤销自愈就静默失效，表现为「`Ctrl+Z` 没有反应」而且没有报错。
- 证据：
```ts
      if (undo && /历史已失效|打点已变更/.test(String(err))) {
        history.clearHistory(page.id);
        await reload();
      }
```
（后端文案 `src-tauri/src/db/repo_workbench_sync.rs:147`：`"该页已由流水线更新，撤销历史已失效，请基于当前最新内容继续编辑".to_string(),`）
- 影响：跨端文案耦合，后端重构时容易破坏前端行为。
- 修复方向：后端为这类错误返回稳定的错误码（例如在 `AppError` 中增加带码的变体，或使用固定前缀），前端按错误码判断。
- 验收标准：`grep -n "历史已失效\|打点已变更" src/` 无命中；`npm run typecheck` 与 `cargo check` 通过。
- 涉及文件：src/components/workbench/useRegionEdits.ts、src-tauri/src/db/repo_workbench_sync.rs
- 冲突组：G8（后端文件与 G3 协调）

### NM-065 · P3 · 已确认 · src/components/workbench/RegionStyleFields.tsx:72 · 样式数值输入
- 维度 / 违反：C1、C7 — 前端数值输入缺少钳制与有限性防护（后端有兜底）
- 问题：(1) 单框样式的行高、字距、旋转、描边宽输入只有 HTML 的 `min` / `max` 属性（不阻止键入），`buildPreviewRegion`（useInspectorDraft.ts:42-46）也不钳制。输入 `-5` 或 `999` 会先进入实时预览造成排版畸形，落库时才被后端 `sanitize_style_nums`（repo_workbench.rs:46-54）静默改成钳制值，用户输入与保存值不一致。(2) `NumericStepperInput.commit` 中对空输入执行 `Number(raw.trim())` 得到 0，清空输入框失焦后值被改成 `clamp(0)`；`Math.round` 是硬编码的，组件复用到小数字段会静默取整。(3) `src/components/workbench/WorkbenchTranslationAdvanced.tsx:33-34` 的 `Number(settingsMap['detector.conf_threshold'] ?? 0.28)` 没有有限性防护，库中存了非数值时滑块显示 NaN。
- 证据：
```tsx
<Input
  type="number"
  step={0.05}
  min={0.8}
  max={2.5}
  disabled={disabled}
  value={draftStyle.lh}
  onChange={(e) => onChange((s) => ({ ...s, lh: e.target.value }))}
  onBlur={onCommit}
/>
```
（提交值无钳制，`src/components/workbench/useInspectorDraft.ts:42-46`：）
```ts
const fs = st.fs.trim() ? Number(st.fs) : null;
const lh = Number(st.lh) || 1.25;
const ls = Number.isFinite(Number(st.ls)) ? Number(st.ls) : 0;
const rot = Number.isFinite(Number(st.rot)) ? Number(st.rot) : 0;
const sw = Math.max(0, Number(st.sw) || 0);
```
- 影响：越界值预览畸形、保存值与输入不符；清空输入被改成 0；极端情况下显示 NaN。后端的兜底保证不会写入脏数据。
- 修复方向：前端按后端 `sanitize_style_nums` 的同值域钳制；空输入回退原值；取整做成可选 prop；`Number(...)` 的结果用 `Number.isFinite` 包裹并回退默认值。
- 验收标准：行高输入 `-5` 失焦后草稿与保存值都是 0.8；清空字号偏移输入后保持原值；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/useInspectorDraft.ts、src/components/workbench/RegionStyleFields.tsx、src/components/workbench/NumericStepperInput.tsx、src/components/workbench/WorkbenchTranslationSettings.tsx、src/components/workbench/WorkbenchTranslationAdvanced.tsx
- 冲突组：G8

### NM-066 · P3 · 已确认 · src/components/workbench/TypesetApplyFooter.tsx:14 · `TypesetApplyFooter`
- 维度 / 违反：R10 邻近 — AGENTS.md §5「严禁静默覆盖人工精修」（保守化建议）
- 问题：「覆盖已手动精修的气泡样式」复选框默认勾选（`useState(true)`）。用户点「应用到全部 / 应用到整卷」时，没有主动选择就会覆盖本页（或整本）未加锁的 `manual_edited` 框的样式；「应用到整卷」没有确认对话框，应用后 `history.clearAll()`，也不可撤销。后端会跳过整页锁与框锁，复选框也有明示文案，所以不算严格意义的静默，定为 P3。
- 证据：
```tsx
const [applyScope, setApplyScope] = useState<'page' | 'book'>('page');
const [overrideManual, setOverrideManual] = useState(true);
```
- 影响：一键改写全部手动调过样式的框，而且无法撤销。
- 修复方向：`overrideManual` 默认改为 `false`；范围为整卷时点击前弹确认，注明影响框数。
- 验收标准：新会话打开面板时复选框未勾选；选择整卷后点击出现确认框；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/TypesetApplyFooter.tsx、src/components/workbench/useWorkbenchState.ts
- 冲突组：G8

### NM-067 · P3 · 已确认 · src/components/workbench/WorkbenchModals.tsx:65 · 标签与外置字体加载
- 维度 / 违反：C2 — 被吞掉的加载错误
- 问题：两处 `catch(() => undefined)`。转存弹窗打开时 `api.listTags()` 失败被吞掉，标签区显示为空，用户分不清「没有标签」和「加载失败」；`FontPicker.pickCustom` 中 `ensureCustomFontLoaded(f)` 失败后仍然写入 `font_family`，画布静默回退到 sans-serif，用户不知道字体没有生效。
- 证据：
```tsx
useEffect(() => {
  if (!promoteOpen) return;
  void api.listTags().then(setTags).catch(() => undefined);
}, [promoteOpen]);
```
（`src/components/workbench/FontPicker.tsx:61`：`await ensureCustomFontLoaded(f).catch(() => undefined);`）
- 影响：加载失败没有提示；字体不生效但设置已经保存。
- 修复方向：改为 `onNotify('error', ...)`；字体加载失败时不写入 `font_family`。
- 验收标准：模拟 `listTags` reject 时出现错误提示；`npm run typecheck` 通过。
- 涉及文件：src/components/workbench/WorkbenchModals.tsx、src/components/workbench/FontPicker.tsx
- 冲突组：G8

### NM-068 · P3 · 已确认 · src/main.tsx:6 · `main`
- 维度 / 违反：C1、C4 — 缺少顶层错误边界
- 问题：入口直接渲染 `<StrictMode><App /></StrictMode>`，全库没有 ErrorBoundary、`componentDidCatch` 或 `getDerivedStateFromError`。任一页面在渲染期抛出未预期异常时，React 会卸载整棵组件树，应用白屏，只能重启，工作台未保存的内存草稿随之丢失。这是缺失的防护，没有发现具体的触发路径。
- 证据：
```tsx
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
```
- 影响：任一渲染异常 → 全应用白屏。
- 修复方向：在 App 外包一层顶层 ErrorBoundary（按 Tab 粒度各包一个更好），fallback 提供「重新加载界面」按钮和错误摘要。
- 验收标准：临时在某页面的 render 中 `throw new Error('x')`，应用显示 fallback 而不是白屏；`npm run typecheck` 通过。
- 涉及文件：src/main.tsx（新增 src/components/ErrorBoundary.tsx）
- 冲突组：G17

### NM-069 · P3 · 已确认 · src/lib/exportSinglePagePng.ts:31 · `exportSinglePagePng`
- 维度 / 违反：W5 — 导出结果与预期不符且无提示
- 问题：单页快捷导出把 `confirmRaw` 硬编码为 `async () => true`。该页没有擦除底图（`require_clean=1` 返回 409）时直接取原图导出，用户拿到带原文的图却没有任何提示。全书导出对同一场景会询问（ExportBookModal.tsx:124-129）。
- 证据：
```ts
  const { bytes } = await rasterizePageToBytes(
    page,
    regions,
    fonts,
    'png',
    true,
    false,
    async () => true,
    policy,
  );
```
- 影响：对未擦除的页执行单页导出 → 得到未擦除的原图，没有提示。
- 修复方向：由调用方传入带界面的 `confirmRaw`（弹确认，或导出后提示「该页为原图」）。
- 验收标准：删除某页底图后执行单页导出，出现确认或提示；`npm run typecheck` 通过。
- 涉及文件：src/lib/exportSinglePagePng.ts
- 冲突组：G17

### NM-070 · P3 · 待验证 · src/lib/textExchange.ts:114 · `matchRegion`
- 维度 / 违反：C7 — 外部文件兼容
- 问题：中心距离匹配用归一化阈值 `0.08 * 0.08`。本项目自己导出的 LabelPlus 文件，中心坐标是归一化值；外部原生 LabelPlus 工具导出的坐标如果是图片像素坐标，平方距离会恒超阈值，中心匹配全部落空，只剩 `region_id`、bbox、index 兜底。失败模式是「不写入」，在安全一侧，只是功能降级。外部工具的坐标系是仓库之外的事实，没有验证过，故确信度为「待验证」。
- 证据：
```ts
  const center = item.center ?? (item.bbox ? [item.bbox[0] + item.bbox[2] / 2, item.bbox[1] + item.bbox[3] / 2] : null);
  if (center) {
    let best: RegionItem | null = null;
    let bestDist = 0.08 * 0.08;
```
- 影响：若成立，导入外部 LabelPlus 文件且框序错位时，大量条目匹配不上。
- 验证步骤：用 LabelPlus 官方工具导出一个 txt，看中心坐标是否为像素量级；导入本应用后查看统计面板里「未找到对应气泡」的数量。
- 修复方向：坐标量级明显大于 1 时，按页面宽高换算成归一化值后再匹配。
- 验收标准：新增测试 `external_labelplus_pixel_center_matches`——构造像素坐标的 center，页面宽高已知时断言能匹配到正确的框；`npm run typecheck` 通过。
- 涉及文件：src/lib/textExchange.ts、src/lib/textExchangeParse.ts
- 冲突组：G17

### NM-071 · P3 · 已确认 · src/components/reader/ReaderPageSurface.tsx:87 · `ReaderPageSurface` 等三处 `<img>`
- 维度 / 违反：C7 — 图片加载失败没有兜底
- 问题：ReaderPageSurface.tsx:87-94、BookCard.tsx:62-69、BookDetailModal.tsx:161-163 三处 `<img>` 只处理 `onLoad`，没有 `onError`。`nm://` 请求失败（底图损坏、文件被占用）时显示的是浏览器的默认破图标，没有占位和提示。
- 证据：
```tsx
      <img
        src={src}
        alt={`第 ${page.page_index + 1} 页`}
        width={natW}
        height={natH}
        loading="lazy"
        decoding="async"
        onLoad={(e) => {
```
- 影响：图片加载失败时界面出现破图，用户不知道原因。
- 修复方向：增加 `onError`，切换到占位图并给出「加载失败」的提示（阅读器里可以提供「使用原图」入口）。
- 验收标准：删除某页底图后打开阅读器，显示占位与提示；`npm run typecheck` 通过。
- 涉及文件：src/components/reader/ReaderPageSurface.tsx、src/components/bookshelf/BookCard.tsx、src/components/bookshelf/BookDetailModal.tsx
- 冲突组：G9

### NM-072 · P3 · 已确认 · src/components/bookshelf/BookFormModal.tsx:103 · `handleSubmit`
- 维度 / 违反：C2 — 部分成功后的状态不一致
- 问题：新建模式下 `createBook` 成功后紧接着 `importChapterToBook`；后者失败时进入 catch，既不刷新书架，也不关闭弹窗。实际上书已经建好了，但用户在书架上看不到它，重试会再建一本同名空书。
- 证据：
```tsx
      if (mode.kind === 'create') {
        saved = await api.createBook(cleanTitle, lang, sfx, desc, tagIds);
        if (chPick) {
          await api.importChapterToBook(saved.id, chTitle.trim() || '第 1 话', chPick.sourceType, chPick.paths);
        }
        onNotify('info', chPick ? `已创建书籍《${cleanTitle}》并导入第 1 话` : `已创建空书籍《${cleanTitle}》`);
```
- 影响：导入首章失败 → 书架不显示新建的书，重试会产生重复书籍。
- 修复方向：create 成功后立即 `onRefreshBooks()`；导入章节失败时单独提示「书籍已创建，但章节导入失败」，并关闭弹窗或让用户选择重试导入。
- 验收标准：模拟 `importChapterToBook` reject，断言书架出现新书且提示明确；`npm run typecheck` 通过。
- 涉及文件：src/components/bookshelf/BookFormModal.tsx
- 冲突组：G9

### NM-073 · P3 · 已确认 · src/components/reader/ReaderToolbar.tsx:88 · 方向选择框 `onChange`
- 维度 / 违反：W4 — 阅读方向与布局模式的联动
- 问题：阅读方向选 webtoon 时，联动把布局设为条漫（`layout_mode: 'strip'`）；但之后把布局改回单页或双页时，`read_direction` 仍然是 webtoon。于是出现「单页布局加 webtoon 方向」这种组合，翻页方向与界面显示的阅读方向对不上。
- 证据：
```tsx
            onChange={(e) => {
              const dir = e.target.value as ReadingStateItem['read_direction'];
              onSaveState(dir === 'webtoon' ? { read_direction: dir, layout_mode: 'strip' } : { read_direction: dir });
            }}
```
- 影响：先选 webtoon 再改回单页 → 阅读方向仍是 webtoon，需要再手动改一次。
- 修复方向：布局从条漫改回单页或双页时，如果 `read_direction` 是 webtoon，恢复为该书上一个非 webtoon 方向或默认方向。
- 验收标准：手动验证 webtoon 改 single 之后，阅读方向不再是 webtoon；`npm run typecheck` 通过。
- 涉及文件：src/components/reader/ReaderToolbar.tsx
- 冲突组：G9

### NM-074 · P3 · 已确认 · src/components/bookshelf/TagManagerModal.tsx:147 · `TagManagerModal`
- 维度 / 违反：交互防护 — 破坏性操作缺少确认（与 NM-004 同类，影响较小）
- 问题：标签管理弹窗里，删除标签的按钮单击直发 `handleDelete`，没有确认。删除标签会同时解除所有书籍与该标签的关联。
- 证据：
```tsx
                  <Button size="icon" variant="ghost" disabled={busy} onClick={() => void handleDelete(t)} title="删除标签">
                    <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                  </Button>
```
- 影响：误点 → 标签及其全部关联丢失，需要重建并逐本重新打标。
- 修复方向：增加 ConfirmDialog。
- 验收标准：点击删除先出现确认框；`npm run typecheck` 通过。
- 涉及文件：src/components/bookshelf/TagManagerModal.tsx
- 冲突组：G9

### NM-075 · P3 · 已确认 · src/components/bookshelf/BookDetailModal.tsx:42 · `loadChapters`
- 维度 / 违反：C4 — 过期响应
- 问题：`loadChapters` 直接 `setChapters(await api.listBookChapters(bid))`，没有过期响应校验。快速切换书籍时，先发出的请求如果后返回，章节列表会被旧书的数据覆盖。
- 证据：
```tsx
  const loadChapters = async (bid: string) => {
    try {
      setChapters(await api.listBookChapters(bid));
    } catch (err) {
      onNotify('error', String(err));
    }
  };
```
- 影响：快速切换书籍 → 当前书的详情里显示另一本书的章节列表；此时点删除章节会删到另一本书的章节（与 NM-004 叠加）。
- 修复方向：用请求序号或 effect 的 cancelled 标志丢弃过期响应。
- 验收标准：新增测试 `load_chapters_ignores_stale_response`——两次调用乱序完成，断言最终 state 是后发起那次的结果；`npm run typecheck` 通过。
- 涉及文件：src/components/bookshelf/BookDetailModal.tsx
- 冲突组：G9

### NM-076 · P3 · 高 · src/components/reader/ReaderPageView.tsx:66 · `ReaderPageView` 卸载 flush
- 维度 / 违反：W4 — `scroll_offset_y` 记忆
- 问题：滚动位置用 300ms 防抖保存，卸载时的 flush 只在 effect cleanup 里触发。用户直接关闭窗口（而不是切换页面）时，最后一段滚动位置没有落盘。没有做运行期验证，故确信度为「高」。
- 证据：
```tsx
  useEffect(() => {
    return () => {
      if (debounceRef.current) {
        window.clearTimeout(debounceRef.current);
        debounceRef.current = null;
        if (pendingScrollRef.current) {
          onScrollMemory(pendingScrollRef.current.y, pendingScrollRef.current.idx);
          pendingScrollRef.current = null;
        }
      }
    };
  }, [state.book_id, state.layout_mode, onScrollMemory]);
```
- 影响：直接关窗 → 下次打开时位置回退最多 300ms 的滚动距离，外加一次尚未发出的保存。
- 修复方向：缩短防抖，或在 `visibilitychange` / `pagehide` 事件里同步 flush（Tauri 下可以配合 `onCloseRequested`）。
- 验收标准：滚动后立刻关窗再打开，位置与关闭前一致；`npm run typecheck` 通过。
- 涉及文件：src/components/reader/ReaderPageView.tsx
- 冲突组：G9

### NM-077 · P3 · 已确认 · src/components/settings/GeneralSection.tsx:15 · `GeneralSection`
- 维度 / 违反：M2 — 死代码
- 问题：设置页改版后直接编排四张卡，`GeneralSection` 已经没有调用方（`grep -rn "GeneralSection" src/` 只命中它自身）。它本身是未提交改动中的文件。
- 证据：
```tsx
export function GeneralSection({
  settingsMap,
  fontsDir,
  fonts,
  onSetSetting,
  onOpenFontsDir,
}: GeneralSectionProps) {
```
- 影响：没有运行时影响；它的 props 契约已经和现有实现漂移。
- 修复方向：删除该文件。
- 验收标准：`grep -rn "GeneralSection" src/` 无命中；`npm run typecheck` 通过。
- 涉及文件：src/components/settings/GeneralSection.tsx
- 冲突组：G10

### NM-078 · P3 · 已确认 · src/components/settings/FontsManageCard.tsx:40 · `FontsManageCard`
- 维度 / 违反：M3 — 文案与代码不符
- 问题：字体外置目录的空态文案写「放入 .ttf/.otf 后重启或重新扫描即可自动优先选用」，但卡片只有「打开字体目录」按钮；字体列表只在设置页挂载时加载一次，「重新扫描」按钮只刷新模型，不刷新字体。
- 证据：
```tsx
            外置 fonts/ 暂无自定义字体（已扫描到 {systemFonts.length} 个系统字体；放入 .ttf/.otf 后重启或重新扫描即可自动优先选用）。
```
- 影响：用户按文案找不到「重新扫描」，放入字体后以为导入失败。
- 修复方向：增加「重新扫描字体」按钮（重新调用 `api.listFonts()`），或者把文案改成「重新进入设置页后生效」。
- 验收标准：向数据根的 `fonts/` 放入一个 .ttf 后点击新按钮，自定义字体立即出现；`npm run typecheck` 通过。
- 涉及文件：src/components/settings/FontsManageCard.tsx、src/pages/SettingsPage.tsx、src/components/settings/useSettingsData.ts
- 冲突组：G10

### NM-079 · P3 · 已确认 · src/pages/SettingsPage.tsx:184 · 恢复信任确认对话框
- 维度 / 违反：S7 — 信任确认的核对能力
- 问题：恢复信任确认对话框的 description 用 `\n\n` 拼接后端返回的多行来源预览，而 ConfirmDialog 用单个 `<p>` 渲染（ConfirmDialog.tsx:67），换行被折叠成空格。最多 6 项新增来源（含网络路径警告）挤成一段，用户在「信任这些来源并恢复」之前很难逐项核对。
- 证据：
```tsx
        description={`仅在信任备份 ${data.trust?.filename ?? ''} 时继续。未知来源可能引用本机敏感文件，访问网络路径还可能向远端暴露身份信息。请核对以下来源。\n\n${data.trust?.preview ?? ''}`}
```
- 影响：恢复含多个新增来源的备份时，来源清单不能分行阅读，增加误信任的风险。
- 修复方向：ConfirmDialog 的 description 容器加 `whitespace-pre-line`，或者把 preview 按行拆成列表。
- 验收标准：构造引用多来源的备份触发信任确认，来源列表逐行显示；`npm run typecheck` 通过。
- 涉及文件：src/pages/SettingsPage.tsx、src/components/ui/ConfirmDialog.tsx
- 冲突组：G10

### NM-080 · P3 · 已确认 · src/components/settings/ModelsSection.tsx:135 · `ModelsSection`
- 维度 / 违反：交互防护、R7 邻近 — 破坏性操作缺少确认
- 问题：http_plugin 凭据的「清除」按钮直接执行 `onDeleteHttpSecret(m.id, m.task)`，没有确认；同页供应商区域的「清除 Key」有 ConfirmDialog。按钮紧邻「保存」，误触就会从 Windows 凭据管理器删除该插件的 token。
- 证据：
```tsx
                      <Button size="sm" variant="ghost" onClick={() => void onDeleteHttpSecret(m.id, m.task)}>
                        清除
                      </Button>
```
- 影响：误触 → 生成式重绘、超分请求因无凭据而失败，需要重新获取 token。
- 修复方向：与供应商区域保持一致，增加确认对话框。
- 验收标准：点击「清除」先弹确认；`npm run typecheck` 通过。
- 涉及文件：src/components/settings/ModelsSection.tsx
- 冲突组：G10

### NM-081 · P3 · 已确认 · src/components/settings/BackupSection.tsx:168 · `BackupSection`
- 维度 / 违反：R6 — 恢复确认文案
- 问题：恢复确认的描述只说明会执行 `integrity_check` 并把当前库留底为 `pre-restore-*.zip`，没有直接告诉用户恢复会**整体替换**当前书架与随包缓存（DB_SCHEMA.md §3 的整代交换语义）。
- 证据：
```tsx
        description={
          restoringFile
            ? `恢复 ${restoringFile} 前会自动执行 PRAGMA integrity_check 并把当前数据库备份留底为 pre-restore-*.zip。`
            : ''
        }
```
- 影响：用户可能以为恢复是增量合并。
- 修复方向：文案增加「恢复将整库替换当前书架与随包缓存，现有数据以 pre-restore 留底，可再次恢复撤销」。
- 验收标准：确认文案包含替换与留底说明；`npm run typecheck` 通过。
- 涉及文件：src/components/settings/BackupSection.tsx
- 冲突组：G10

### NM-082 · P3 · 已确认 · src-tauri/src/commands/settings_validation.rs:145 · `validate_setting_value`
- 维度 / 违反：C5、C7 — 设置值缺值域校验
- 问题：设置键白名单有 37 个键，但 `validate_setting_value` 只覆盖其中一部分。`inpaint.strategy`、`default.sfx_policy`、`translation.timeout_secs`、`translation.active_provider_id`、`model.active.detector` / `ocr` / `inpaint` / `upscale`、`typeset.default_font_family`、`typeset.default_line_height`、`typeset.default_stroke_width` 落入 `_ => {}`，任意 JSON 值都能保存成功。下游读取时类型不符就静默回落默认（例如擦除策略回落 `Lama`，`default.sfx_policy` 回落 `skip`）。前端目前只发固定枚举，所以没有实际损害。
- 证据：
```rust
        _ => {}
    }
    Ok(())
}
```
- 影响：前端 bug 或手工改库写入非法值时，设置页显示保存成功，运行时静默使用默认值。
- 修复方向：为剩余的键补齐值域校验（`inpaint.strategy` 限 `lama|auto|solid_fill`，`default.sfx_policy` 限 `skip|translate`，超时与行高限数值区间，模型与供应商标识限标识符格式或空串）。
- 验收标准：新增测试 `reject_invalid_setting_values`——`set_setting_value("default.sfx_policy", json!("SKIP"))` 与 `set_setting_value("inpaint.strategy", json!(123))` 必须返回 Validation 错误；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/commands/settings_validation.rs
- 冲突组：G11

### NM-083 · P3 · 高 · src-tauri/src/commands/books.rs:111 · `delete_book` 等同步 command
- 维度 / 违反：C3 — 同步 command 中的重 IO
- 问题：`delete_book`、`batch_delete_books`、`delete_chapter`、`reset_quick_workspace` 是同步的 `#[tauri::command]`，直接执行目录级递归删除（`cache/clean/` 下对应书籍的目录里可能有数百张 PNG）；`list_fonts` 同步遍历系统字体目录；`get_app_info` 在 cuda feature 下首次调用会触发 CUDA 设备探测。Tauri 2 的同步 command 在主线程执行，这些操作没有用 `spawn_blocking` 隔离。没有做运行期计时，故确信度为「高」。
- 证据：
```rust
#[tauri::command]
pub fn delete_book(state: State<'_, AppState>, book_id: String) -> AppResult<()> {
    let _guard = state.try_acquire_lock("删除书籍", "移除书籍")?;
    repo_books::delete_book(&state.db, book_id)
}
```
- 影响：删除大书的缓存或首次探测 CUDA 时，界面可能出现可感知的停顿；不损坏数据。
- 修复方向：改为 async command 加 `spawn_blocking`（与同文件的 `import_book_*` 一致）。
- 验收标准：构造含 500 个 PNG 的缓存目录后调用 `delete_book`，手动观察界面没有停顿；`cargo check --manifest-path src-tauri/Cargo.toml --all-targets` 通过。
- 涉及文件：src-tauri/src/commands/books.rs、src-tauri/src/commands/chapters.rs、src-tauri/src/commands/settings.rs
- 冲突组：G11

### NM-084 · P3 · 已确认 · src-tauri/src/commands/settings.rs:157 · `delete_provider`
- 维度 / 违反：C2 — 部分失败后的状态不一致；R7 邻近
- 问题：`delete_provider` 先把供应商从 `translation.providers` 删除，再调用 `credentials::delete_secret`。凭据删除失败时 `?` 直接返回错误：库里已经没有这个供应商，Windows 凭据管理器里却留着它的 API Key（孤儿凭据），而界面因为收到了错误，仍然显示删除失败。之后用户如果用同一个 `provider_id` 重新创建供应商并且不填 key，`endpoint::save` 在 `api_key` 为空时会保留旧 token，新供应商会静默沿用那把以为已经删掉的 key。
- 证据：
```rust
    repo_settings::set_setting(&state.db, "translation.providers".to_string(), serde_json::to_value(&next)?)?;
    let acc = credentials::provider_account(&provider_id);
    credentials::delete_secret(&acc)?;
```
- 影响：凭据删除失败 → 界面与实际状态不一致，凭据残留，并在重建同 id 供应商时被静默复用。
- 修复方向：先删凭据，成功后再删库记录（凭据不存在视为成功）；命令的返回结果要与最终状态一致。
- 验收标准：新增测试 `delete_provider_removes_secret_first`——注入凭据删除失败，断言库中的供应商仍然存在且返回错误；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/commands/settings.rs
- 冲突组：G11

### NM-085 · P3 · 已确认 · src-tauri/src/tests_phase2.rs:167 · `test_real_gpu_models_smoke` 与 `pdf_search_reader_gate`
- 维度 / 违反：T1 — `#[ignore]` 的合理性及替代覆盖
- 问题：(1) `test_real_gpu_models_smoke` 是裸 `#[ignore]`，没有理由字符串；它使用真实数据目录的模型，但检测结果绑定到 `_det_res` 之后被丢弃，即使运行了也只是「不 panic 就通过」。(2) tests_final_audit_r6_text.rs:187-225 的 `pdf_search_reader_gate` 因为依赖 pymupdf / pypdfium2 被忽略，CI 没有替代覆盖，所以「PDF 检索层能被真实阅读器检索」这条门禁实际上从不执行；它的失败消息写「样本保留在 {:?}」，但 `TempDirGuard` 在 unwind 时已经把样本删掉了。
- 证据：
```rust
/// 真机 GPU 集成测试：使用本机 %APPDATA%\NewMangaV2\models\ 真实 3 套模型在 RTX 5070 Ti 上执行一次推理
#[test]
#[ignore]
fn test_real_gpu_models_smoke() {
    let paths = AppPaths::resolve_default().unwrap();
```
（`src-tauri/src/tests_final_audit_r6_text.rs:187-189`：）
```rust
#[test]
#[ignore = "需要开发环境安装 pymupdf 和 pypdfium2"]
fn pdf_search_reader_gate() {
```
- 影响：两条关键门禁（真机 GPU 推理、PDF 检索层）在 CI 与日常 `cargo test` 中都不验证。
- 修复方向：给裸 `#[ignore]` 补理由字符串；冒烟测试至少断言检测框数量大于 0；`pdf_search_reader_gate` 接入 CI 的可选 job（安装依赖后去掉 ignore），失败时把样本复制到临时目录下的固定位置再报告路径。
- 验收标准：`grep -n "#\[ignore\]" src-tauri/src/` 的每一处都带理由字符串；手动执行 `cargo test --manifest-path src-tauri/Cargo.toml --lib -- --ignored` 时两个测试都有有效断言。
- 涉及文件：src-tauri/src/tests_phase2.rs、src-tauri/src/tests_final_audit_r6_text.rs
- 冲突组：G16

### NM-086 · P3 · 已确认 · src-tauri/src/tests_audit_round3.rs:158 · 三处「只执行、不验证」的测试
- 维度 / 违反：T1 — 断言与注释不符，或者没有断言
- 问题：(1) tests_audit_round3.rs:158-162 的注释写「真实 EngineHub 中毒后仍可正常恢复」，但 `release_detector()` 之后没有任何断言。(2) tests_vram_reclaim.rs:155-156 调用 `shrink_host_memory` 与 `trim_cuda_mempool` 后直接结束，没有断言。(3) tests_phase4_fixes.rs:219-225 的注释写「HttpUpscalePlugin 导出路径使用 default_scale 而不硬编码 2」，但只构造了插件，没有验证倍率，而 NM-011 表明 `default_scale` 实际上被丢弃了。
- 证据：
```rust
    // 1. 真实 EngineHub 中毒后仍可正常恢复、空 files 不可就绪
    let hub = EngineHub::new();
    hub.poison_detector_for_test();
    hub.release_detector();
```
- 影响：三处测试是「只执行、不验证」，对应的行为回退时不会被发现（NM-011 就是一例）。
- 修复方向：补上有效断言。(1) 断言 release 之后能重新加载检测器；(2) 断言调用返回正常且不 panic，或给出明确的可观测断言；(3) 断言输出宽高是 `defaults.scale` 倍（与 NM-011 的修复一起做）。
- 验收标准：三个测试都至少有一条行为断言；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/tests_audit_round3.rs、src-tauri/src/tests_vram_reclaim.rs、src-tauri/src/tests_phase4_fixes.rs
- 冲突组：G16

### NM-087 · P3 · 高 · src-tauri/src/tests_final_audit_r5_pipe.rs:240 · `test_r5_p2_01_inflight_append_p2_07_force_lama_and_p2_12_async_nonblocking`
- 维度 / 违反：T1 — 依赖真实调度的时序断言
- 问题：测试用 120ms 的写锁延迟、15ms 的 sleep 和 8×12ms 的 sleep 计数来验证「async 非阻塞」，最后 `assert!(ticks >= 3)`。在负载高的 CI 机器上，调度抖动很容易让计数低于 3，造成偶发失败。没有在慢机器上复现过，故确信度为「高」。
- 证据：
```rust
    let db_delay = db.clone();
    std::thread::spawn(move || {
        let _ = db_delay.write(|_| { std::thread::sleep(Duration::from_millis(120)); Ok(()) });
    });
    std::thread::sleep(Duration::from_millis(15));
```
- 影响：CI 偶发红灯，久而久之会被加上 ignore。
- 修复方向：改用确定性的同步原语（写锁在测试显式放行之后才释放），断言「操作未完成期间事件循环仍能处理其他任务」，不依赖真实时间。
- 验收标准：连续运行该测试 50 次全部通过；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/tests_final_audit_r5_pipe.rs
- 冲突组：G16

### NM-088 · P3 · 已确认 · src-tauri/src/tests.rs:36 · `TempDirGuard::drop`
- 维度 / 违反：T2 — 测试隔离的清理可靠性
- 问题：删除临时目录失败时只等待 10ms 重试一次就静默放弃。Windows 上文件句柄延迟释放很常见（SQLite、内存映射、杀毒软件扫描），清理失败会在 `%TEMP%` 留下测试目录，长期积累。不触碰真实数据目录。
- 证据：
```rust
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
```
- 影响：`%TEMP%` 逐渐堆积测试残留。
- 修复方向：指数退避重试若干次（如 5 次，最长约 1 秒），仍失败时用 `eprintln!` 输出路径。
- 验收标准：连续运行三轮 `cargo test --manifest-path src-tauri/Cargo.toml --lib` 后，`%TEMP%` 下没有新增的测试目录。
- 涉及文件：src-tauri/src/tests.rs
- 冲突组：G16

### NM-089 · P3 · 高 · src-tauri/src/tests_logging_and_fixes.rs:33 · `LogDirGuard`
- 维度 / 违反：T2、C3 — 测试之间的全局状态互扰
- 问题：`LogDirGuard::new` 调用 `set_logs_dir_for_test` 切换**进程级全局**的日志目录，Drop 时恢复。保护它的 `LOG_TEST_LOCK` 是 tests_logging_and_fixes.rs 的文件私有锁；其他测试文件里凡是会写日志的测试（生产代码大量调用 `log_error`）都可能在切换期间把日志写进别人的临时目录。cargo test 默认多线程并行，这些测试之间没有共同的锁。没有复现过具体的失败用例，故确信度为「高」。
- 证据：
```rust
    fn new(tag: &str) -> Self {
        let dir = temp_logs_dir(tag);
        let prev = set_logs_dir_for_test(Some(dir.clone()));
        Self { prev, dir }
    }
```
- 影响：并行测试可能互相影响日志断言；其他测试在切换窗口内写的日志会落到已经被删除的目录。
- 修复方向：把日志目录测试与「会写日志的测试」放进同一个串行组（共享一个全局测试锁），或者让日志目录成为按实例传递的参数，而不是进程级全局。
- 验收标准：`cargo test --manifest-path src-tauri/Cargo.toml --lib` 连续运行 20 次没有偶发失败；`--test-threads=1` 与默认并行的结果一致。
- 涉及文件：src-tauri/src/tests_logging_and_fixes.rs、src-tauri/src/logging.rs
- 冲突组：G16（logging.rs 与 G12 协调）

### NM-090 · P3 · 高 · src-tauri/src/tests_phase4_export.rs:177 · `test_phase4_http_plugin_manifest_and_mock_e2e` 等两处
- 维度 / 违反：T2 — 不读写真实凭据管理器
- 问题：`scan_models_dir` 对 http_plugin 模型会经 `endpoint::plugin(...)` 探测凭据是否存在，以填充 `has_secret`（registry.rs:210-211）。tests_phase4_export.rs:177-179 与 tests_phase4_fixes.rs:207-211 调用了 `scan_models_dir`，于是这两个测试会只读访问**真实的 Windows 凭据管理器**（查询 `NewMangaV2` 服务下对应账户是否存在）。它不写入，也不读取密钥内容，但没有遵守「测试不读写真实凭据管理器」的隔离要求。基线运行时这两个测试已经执行（在 150 passed 之内）。
- 证据：
```rust
    let scanned = scan_models_dir(&models_dir).unwrap();
    assert_eq!(scanned.len(), 2);
    assert!(scanned.iter().all(|m| m.weights_ready));
```
（另一处在 `src-tauri/src/tests_phase4_fixes.rs:207-211`，并断言了 `ok.has_secret`）
- 影响：测试结果依赖本机凭据管理器的状态（本机恰好存有同名账户时，`has_secret` 可能不是 `Some(false)`）；违反隔离要求。
- 修复方向：给 `scan_models_dir` 增加一个不探测凭据的入口（或者允许注入凭据探测函数），测试使用不触碰 keyring 的版本。
- 验收标准：新增测试 `scan_models_does_not_touch_keyring`（注入一个会 panic的探针，断言没有被触发）；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/ai/registry.rs、src-tauri/src/tests_phase4_export.rs、src-tauri/src/tests_phase4_fixes.rs
- 冲突组：G16

### NM-091 · P3 · 已确认 · src-tauri/src/tests_workbench_enhancements.rs:58 · 双独立锁回归测试的覆盖缺口
- 维度 / 违反：T1 — 回归测试未覆盖核心数据安全约束
- 问题：锁回归测试（tests_final_audit_r7_lock.rs）实际只覆盖了 `inpaint_locked`（保护掩膜精确匹配、矩形加 5px 保护、底图丢失时的单框重擦）与 `manual_edited`。以下路径没有任何测试：只加了翻译锁（`translation_locked`）的框在批量重跑、失败重试、重新检测后译文保留；单框重译对译锁框的处理；术语回填；文本导入；`page_locked` 对批量流水线（`run_single_page`）的拦截。另外自动排版测试把 `override_manual` 传成 `true`，只断言 `region_locked` 框不被覆盖，这恰好掩盖了 NM-005。
- 证据：
```rust
    let updated = apply_typeset_to_page(&db, &page.id, true).unwrap();
    assert_eq!(updated, 1, "应仅更新未锁定气泡");

    let after = list_page_regions(&db, &page.id).unwrap();
    let r0 = after.iter().find(|r| r.id == regs[0].id).unwrap();
    let r_locked = after.iter().find(|r| r.id == locked.id).unwrap();
```
- 影响：§5 双独立锁是本项目最重要的数据安全约束，其中翻译锁一侧基本没有回归保护；NM-001 与 NM-005 都落在没有测试覆盖的路径上。
- 修复方向：新增 `tests_lock_translation.rs`：对每个写入路径各写一条「加锁 → 触发操作 → 断言未被改动」的用例，与第 4.1 节的矩阵一一对应；为还原笔刷补 NM-001 的验收测试。
- 验收标准：第 4.1 节矩阵的每一行至少有一条对应的锁回归测试；`cargo test --manifest-path src-tauri/Cargo.toml --lib` 通过。
- 涉及文件：src-tauri/src/tests_final_audit_r7_lock.rs、src-tauri/src/tests_workbench_enhancements.rs（新增测试文件）
- 冲突组：G16（在对应的生产代码修复之后进行）

### NM-092 · P3 · 已确认 · MODEL_PLUGIN_SPEC.md:112 · 规范文档互相矛盾或与代码不符
- 维度 / 违反：M3 — 文档一致性
- 问题：(a) http_plugin 凭据账户名：`MODEL_PLUGIN_SPEC.md:112` 写 `http_plugin:{task}:{model_id}`，`DB_SCHEMA.md:16` 写 `account = "http_plugin:{model_id}"`；代码采用前一种格式，并在删除时兼容双删（`src-tauri/src/security/credentials.rs:25`、`src-tauri/src/commands/export.rs:163-166`）。(b) README.md §二.2（47-52 行）的数据目录清单缺 `export-staging\`、`.instance.lock`、`.restore-recovery\`（DB_SCHEMA.md §1 有）以及 `cache\thumb\`、`logs\`（paths.rs:45-48 有）。(c) README.md §二.1（36 行）指向 v0.1.0 Release，当前版本是 0.2.0。(d) tools/model-bench/README.md §1 称「每页附 raw.png」，实际原图在 `golden_raw/`。(e) SETUP_WINDOWS.md §1.5（16-20 行）称「两条命令」，实际列了三条。(f) `nm://` 实际注册了第五条路由 `page/{id}/thumb` 与 `require_clean=1` 查询参数（`src-tauri/src/media/protocol.rs:50`、55-58），AGENTS.md §1 与 DB_SCHEMA.md §4 的白名单都没有列入；实现仍然按主键查库、不接受磁盘路径，符合红线意图。
- 证据：
（`src-tauri/src/media/protocol.rs:55-58`）
```rust
    let (cache_ctl, result) = match segments.as_slice() {
        ["page", page_id, "raw"] => ("no-cache", read_page_raw(&state.db, page_id)),
        ["page", page_id, "clean"] => ("no-cache", read_clean_or_raw(&state.db, page_id)),
        ["page", page_id, "thumb"] => ("public, max-age=3600", read_or_create_page_thumb(&state.db, page_id)),
```
- 影响：以任一份文档为准都会得出与另一份或与代码不一致的结论；按 AGENTS.md 的白名单审计会把 thumb 路由误判为越权。
- 修复方向：以代码为准逐项修订；AGENTS.md §1 与 DB_SCHEMA.md §4 补记 `page/{page_id}/thumb`（含 `max-age=3600` 的缓存语义）与 `require_clean=1`。**修改规范文档已获项目所有者授权（见 7.4 第 4 项），仅限修正与代码不一致的事实描述。**
- 验收标准：`grep -n "thumb" AGENTS.md DB_SCHEMA.md` 有命中；三份文档中的凭据账户名一致；README 的版本号与 `tauri.conf.json` 一致。
- 涉及文件：AGENTS.md、DB_SCHEMA.md、MODEL_PLUGIN_SPEC.md、README.md、SETUP_WINDOWS.md、tools/model-bench/README.md
- 冲突组：G13

### NM-093 · P3 · 已确认 · src-tauri/src/export/archive.rs:24 · `encode_image_bytes`
- 维度 / 违反：W5、M3 — AGENTS.md §3「`PNG / JPEG (q=92) / WebP (q=90)`」
- 问题：启用超分时，导出图像由 Rust 侧的 `encode_image_bytes` 编码，WebP 分支调用 `rgb` 的 `.write_to(&mut Cursor::new(&mut out), ImageFormat::WebP)`。image 0.25.10 的 WebP 编码器只支持无损编码（`codecs/webp/encoder.rs` 的模块文档写明只支持无损，只有 `new_lossless`；image-webp 0.2.5 的默认编码参数 use_lossy 为 false），所以这个分支输出的是无损 WebP，而不是 q=90 的有损 WebP。前端 ExportBookModal.tsx:222 已经提示「启用超分时 WebP 将采用无损编码（体积较大）」，但 AGENTS.md §3 没有记这个特例。不启用超分时走前端 Canvas 编码，WebP 0.9 合规。
- 证据：
```rust
        "webp" => rgb
            .write_to(&mut Cursor::new(&mut out), ImageFormat::WebP)
            .map_err(|e| AppError::Validation(format!("编码超分 WebP 失败: {e}")))?,
```
- 影响：规格与实现不符；无损 WebP 的体积明显大于 q=90。
- 修复方向：image crate 没有 `new_with_quality` 这样的有损 WebP API，**不要尝试改用它**。可行做法：在 AGENTS.md §3 与 README 中把「启用超分时 WebP 为无损编码」记为特例；或者在超分开启时禁用 WebP 选项，只提供 PNG 与 JPEG。
- 验收标准：文档包含该特例说明，或者超分开启时 WebP 选项不可选；`cargo check` 与 `npm run typecheck` 通过。
- 涉及文件：AGENTS.md（或 src/components/export/ExportBookModal.tsx）
- 冲突组：G13

### NM-094 · P3 · 已确认 · src-tauri/Cargo.toml:34 · ort 依赖配置
- 维度 / 违反：M4 — 依赖与构建配置
- 问题：ort 启用了 `download-binaries` feature，默认的 CPU 构建也会在构建期联网下载 ONNX Runtime 二进制。README §四与 SETUP_WINDOWS §1 的前置环境都没有提到构建需要联网（离线环境需要预置二进制）。
- 证据：
```toml
ort = { version = "2.0.0-rc.15", default-features = false, features = ["std", "download-binaries", "copy-dylibs", "tls-native", "ndarray"] }
```
- 影响：离线或受限网络的机器上 `cargo check` 会失败，错误信息来自构建脚本，不容易定位。
- 修复方向：在前置环境文档中写明「首次构建需要联网下载 ONNX Runtime」；同时给出离线做法（预置二进制并通过 ort 支持的环境变量指定位置）。
- 验收标准：README 与 SETUP_WINDOWS 的前置环境包含该说明。
- 涉及文件：README.md、SETUP_WINDOWS.md（可选：src-tauri/Cargo.toml）
- 冲突组：G13

### NM-095 · P3 · 已确认 · .github/workflows/ci.yml:91 · CI 未纳入的门禁
- 维度 / 违反：T3 — CI 守卫范围
- 问题：CI 没有 `cargo check --features cuda`、`cargo clippy`、`cargo fmt --check` 与前端 lint（仓库没有 clippy、rustfmt、eslint 配置）；300 行守卫的扫描路径是 `src`、`src-tauri\src`、`tools`，不含 `src-tauri\examples`。
- 证据：
```yaml
      - name: Cargo check (CPU, all targets)
        run: cargo check --manifest-path src-tauri/Cargo.toml --all-targets
```
（扫描路径，`ci.yml:40`：`$files = Get-ChildItem -Recurse -File -Path src, src-tauri\src, tools | Where-Object {`）
- 影响：CUDA 路径的编译错误只能在开发机上发现；lint 类问题没有守卫。
- 修复方向：CI 增加 `cargo check --features cuda --all-targets`（无 GPU 的 runner 也可以，只编译不运行）、`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、前端 lint；300 行扫描加入 `src-tauri\examples`。
- 验收标准：CI 工作流文件中能看到上述步骤；在 `src-tauri/examples` 中放入 301 行的文件时守卫失败。
- 涉及文件：.github/workflows/ci.yml
- 冲突组：G14

### NM-096 · P3 · 已确认 · tools/model-bench/bench.py:161 · `evaluate_case`
- 维度 / 违反：T4 —「并排对比图」
- 问题：擦除质量的边缘对比图按 `ref_reg[0]["bbox"]` 裁剪，取的是第一个参考框，而不是掩膜的外接框。页面上有多个气泡时，对比图裁到的区域可能完全不包含被擦除的文字，人工复核时看不到真正要看的边缘。
- 证据：
```python
            if ref_reg:
                save_edge_compare(img_ref, img_rust, ref_reg[0]["bbox"], out_dir / f"edge_compare_{ref_case.name}.png")
```
- 影响：边缘放大图对多框页没有参考价值。
- 修复方向：按该页全部掩膜的外接框（或并集）裁剪。
- 验收标准：对多气泡页运行 bench，打开 `edge_compare_*.png`，断言裁剪区域覆盖所有掩膜；`python -m unittest discover -s tools/model-bench -p "test_*.py"` 通过。
- 涉及文件：tools/model-bench/bench.py
- 冲突组：G15

### NM-097 · P3 · 已确认 · tools/model-bench/gen_pytorch_ref.py:188 · `_rfdetr_tile` 与 bench 流程
- 维度 / 违反：T4 — AGENTS.md §4 的指标要求
- 问题：(1) 规范要求 OCR 输出「CER / 逐字一致率」，bench.py 只有 `cer_diff` 与 `cer_box_mean`（bench.py:177、196、253），没有逐字一致率。(2) 规范要求「Rust 侧 Resize 插值与归一化必须与原版预处理逐像素对齐」，MODEL_PLUGIN_SPEC.md §5 也称之为对齐铁律，但对拍套件只比较端到端输出，没有对预处理中间产物做逐像素比对的步骤。Python 侧与 Rust 侧各写一份预处理，对齐与否缺少可证明的机制。
- 证据：
```python
def _rfdetr_tile(sess, tile: Image.Image):
    t_in = torch.from_numpy(np.asarray(tile, dtype=np.float32)).permute(2, 0, 1)[None] / 255.0
    arr = F.interpolate(t_in, size=(1152, 1152), mode="bilinear", align_corners=False, antialias=True)[0].permute(1, 2, 0).numpy()
```
- 影响：对齐出现偏差时，只能从端到端指标的下降间接推断，无法定位到预处理环节；「逐字一致率」无法报告。
- 修复方向：bench.py 增加逐字一致率（整框文本完全正确的框数占比）；让 `model_bench_export.rs` 与 `gen_pytorch_ref.py` 各导出一份预处理后的张量（或其哈希），由 bench.py 比较最大绝对误差。
- 验收标准：`bench_report.json` 中出现 `exact_match_ratio` 与 `preprocess_max_abs_diff` 字段；`python -m unittest discover -s tools/model-bench -p "test_*.py"` 通过。
- 涉及文件：tools/model-bench/bench.py、tools/model-bench/gen_pytorch_ref.py、src-tauri/examples/model_bench_export.rs
- 冲突组：G15

### NM-098 · P3 · 已确认 · tools/web-tests/canvasGeometry.test.ts:21 · 前端测试覆盖
- 维度 / 违反：T1（前端侧）— 测试覆盖
- 问题：`tools/web-tests` 的 8 个测试文件全部只覆盖纯函数（断行、排版、几何换算等），没有 React 组件测试与有状态 hook 测试。本报告中工作台前端的问题（NM-016、NM-017、NM-053 到 NM-067）都落在没有测试的 hook 与组件上。canvasGeometry.test.ts:21-25 只测了 `se` 一个角柄的收缩。
- 证据：
```ts
test('computeResizedBox 保护最小宽高且不越界', () => {
  const shrunk = computeResizedBox([0.1, 0.1, 0.05, 0.05], 'se', -0.2, -0.2);
  assert.ok(shrunk[2] >= 0.015 - 1e-9);
  assert.ok(shrunk[3] >= 0.015 - 1e-9);
});
```
- 影响：前端行为回退没有任何自动拦截；修复上述问题时，验收测试需要先搭测试基础设施。
- 修复方向：引入 React Testing Library 与 `renderHook`，优先给 `useInspectorDraft`（输入法）、`useRegionEdits`（排队保存、撤销自愈）、`usePageHistory`（入栈与清栈）补 hook 测试。
- 验收标准：`npm run test:web` 的用例数增加，并且新增用例覆盖上述三个 hook；`npm run typecheck` 通过。
- 涉及文件：tools/web-tests/（新增测试文件）
- 冲突组：G15（在前端修复之后进行）

## 4. 写入路径 × 锁矩阵（R10）与文件系统写操作清单（R9）

### 4.1 写入路径 × 锁矩阵

「SQL 内」表示锁条件写在该条 UPDATE / DELETE 语句的 WHERE 里；「入口」表示在进入写入前显式检查。「—」表示该路径不涉及此锁保护的资源。路径省略前缀 `src-tauri/src/`。

| # | 写入路径 | 入口 | 写入目标 | translation_locked | inpaint_locked | page_locked | region_locked / manual_edited | 结论 |
|---|---|---|---|---|---|---|---|---|
| 1 | 整卷流水线 · 检测替换框 | pipeline/page_stages.rs:118 → `replace_unlocked_regions` | regions 几何 / 掩膜 | SQL 内 | SQL 内 | orchestrator.rs:194、staggered.rs:162、page_runner.rs:60 | SQL 内 | 通过 |
| 2 | 整卷流水线 · OCR 写回 | page_stages.rs:225 → `update_region_ocr_color` | source_text + 颜色样式 | SQL 内 | — | 同上 | SQL 内（`manual_edited=0 OR trim(source_text)=''`） | 通过（字号未落库，见 NM-007） |
| 3 | 整卷流水线 · 译文写回 | page_runner.rs:170 → :213 / :216 `commit_page_translation` | translated_text + pages 分支状态（同一事务） | 入口 + SQL 内 | — | 同上 | SQL 内（`manual_edited=0 OR trim(translated_text)=''`） | 通过 |
| 4 | 整卷流水线 · 擦除 | page_runner.rs → inpaint_crop.rs:45-49、59、65、70-79 | pages.clean_image_path + 底图像素 | — | blocked + 5px 保护掩膜 | 同上 | ocr_failed 框保护 | 通过 |
| 5 | 失败页重试 / 断点续跑 | 同 1–4，按状态标志过滤 | 同上 | 同上 | 同上 | 同上 | 同上 | 通过（续跑判定见 NM-033） |
| 6 | 单框重译 | pipeline/region_ops.rs:237-247 → :279 | translated_text | 入口 + SQL 内 | — | region_ops.rs:245 | — | 通过 |
| 7 | 单框 OCR | pipeline/region_ocr.rs:31-33、44-46、84-97 | source_text | — | — | 两处检查 | 入口 + SQL 内 | 通过 |
| 8 | 单框重擦 / 强制 LaMa 重擦 / 生成式重绘 | region_ops.rs:143-158 → :190 | 底图像素 + clean_image_path | — | 入口（:146-148） | 入口（:156-158） | ocr_failed（:143） | 通过 |
| 9 | 涂抹重擦笔刷 | pipeline/brush_inpaint.rs:28-49、69 → brush_ops.rs:163 | 底图像素 | — | 5px 掩膜逐像素扣除 | brush_ops.rs:66-68 + 提交事务内二次检查 | — | 通过（提交顺序见 NM-099） |
| 10 | 还原笔刷 | brush_ops.rs:99-133 | 底图像素 | — | **未检查、未扣除** | brush_ops.rs:66-68 | — | **不通过（NM-001）** |
| 11 | 自动排版 · 工作台入口 | command `apply_typeset_settings` → retypeset.rs | 排版样式 | — | — | retypeset.rs:22-24、153 | SQL `region_locked=0`；manual_edited 由用户勾选 | 通过（默认勾选见 NM-066） |
| 12 | 自动排版 · 流水线入口 | retypeset.rs:122 `apply_typeset_to_page(.., true)` | 排版样式 | — | — | retypeset.rs:22-24 | SQL `region_locked=0`；**manual_edited 被强制覆盖** | **不通过（NM-005）** |
| 13 | 工作台编辑（增删框 / 改样式 / 合并 / 快照同步） | commands/workbench.rs → repo_workbench、repo_workbench_sync | regions 全字段 | — | — | `ensure_page_unlocked` | delete / merge 拒绝三锁框；快照带乐观锁与逐框 updated_at 基线 | 通过（多选按钮提示见 NM-053） |
| 14 | 术语提取 | ai/glossary.rs、pipeline/auto_glossary.rs | glossary_terms | — | — | — | — | 通过（不存在译文回填入口） |
| 15 | 文本导入 / 交换 | 前端 `planTextImport` 过滤（textExchange.ts:164）→ `sync_page_regions_snapshot` | translated_text（置 `manual_edited=1`） | 前端过滤 + 后端 `sync_checked` | — | `ensure_page_unlocked` | 拒绝删除锁定框；逐框 updated_at 基线 | 通过（中断行为见 NM-060） |
| 16 | 删除章节 | db/repo_chapters.rs:231-261 | 级联删除 pages / regions + 章节底图缓存 | 级联删除，不区分任何锁 | 同左 | 同左 | 同左 | **不通过**：前端无确认（NM-004）；删缓存前未核对引用（NM-003） |
| 17 | 删除书籍 / 清空快速工作区 | db/repo_books.rs:266-289、db/repo_books_meta.rs | 整书索引与缓存目录 | 整书删除，前端有确认 | 同左 | 同左 | 同左 | 通过 |

补充说明：
- 第 10 行是本次审核唯一的「锁检查缺失」。还原笔刷与涂抹重擦笔刷共用 `load_brush_base_buffers` 与 `commit_brush_clean_page`，差别只在还原笔刷没有构建保护掩膜。
- 第 16 行的删除是用户的显式操作，锁的语义是「保护内容不被流水线或笔刷覆盖」，不约束用户主动删除；问题在于没有确认步骤、文案误导（NM-004），以及缓存删除缺少引用核对（NM-003）。
- 备份恢复是整库换入，不适用逐框锁；换入前经结构、几何与跨书引用校验（S7 通过）。

#### 4.1.1 撤销栈（W1）入栈清单

| 操作 | command | 是否入栈 | 备注 |
|---|---|---|---|
| 单框属性修改、锁切换、智能断行、去换行 | `update_region`（经 `drainRegionUpdates`） | 入栈 | 400ms 防抖 + 失焦 flush（输入法问题见 NM-017） |
| 删除框、合并框、样式同步 | `delete_regions` / `merge_regions` / `sync_page_regions_snapshot` | 入栈 | |
| 撤销 / 重做 | `sync_page_regions_snapshot`（peek 与 commit 两阶段） | 入栈 | 失败时保留历史并 reload（错误判断方式见 NM-064） |
| 文本导入 | `sync_page_regions_snapshot` | 入栈（`onPushHistory`） | |
| 还原笔刷、涂抹重擦 | `restore_clean_brush` / `inpaint_clean_brush` | 不入栈，并清空该页撤销栈 | NM-016 |
| 单框重擦、单框 OCR、单框重译 | `re_inpaint_region` / `ocr_single_region` / `retranslate_region` | 不入栈，完成后清空该页撤销栈 | NM-016 |
| 「应用到全部 / 整卷」 | `apply_typeset_settings` | 不入栈，并清空全部撤销栈 | NM-016、NM-066 |
| 整卷 / 单页流水线 | `run_book_pipeline` / `run_page_pipeline` | 不入栈，结束后清空全部撤销栈 | NM-016 |

栈容量为每页 50 步，跨书切换时清空；跨页没有总量上限（NM-059）。

### 4.2 文件系统写 / 删 / 移动调用清单（生产代码）

已排除 `#[cfg(test)]` 模块内的调用（media/protocol.rs:130-146、export/pdf_writer.rs:145-152）。导入通道（media/importer.rs、importer_scan.rs、importer_pdf.rs）不含任何写调用：ZIP / CBZ 不解压落盘，folder / images / PDF 只建索引。路径省略前缀 `src-tauri/src/`。

| 文件 | 行 | 操作 | 目标路径来源 | 能否指向用户原文件 |
|---|---|---|---|---|
| logging.rs | 28、101-110、192 | create_dir_all / remove_file / rename / append | 数据根 `logs/` 下四个固定文件名 | 否 |
| lib.rs | 123 | 创建锁文件 | 数据根 `.instance.lock` | 否 |
| db/paths.rs | 58-65 | create_dir_all | 数据根标准子目录 | 否 |
| db/source_guard.rs | 125、141 | create_dir_all | `cache/clean/{book_id}`、`cache/thumb/{book_id}`（`valid_id` + 拒绝重解析点 + canonical 父目录复核） | 否 |
| db/backup.rs | 37、51-52、69、82-84、149、191、199 | create_dir_all / remove_file / 写 zip / create_new | `backups/` 下；删除时文件名经 `validate_backup_filename` 且 `reject_referenced_backup` | 否 |
| db/backup_restore.rs | 66、84、128、133、143 | create_dir(_all) / remove_dir_all | `backups/.restore-stage-*`，条目经白名单校验 | 否 |
| db/restore_swap.rs | 96、107、109、120、125、128、143、168、174 | rename / create_dir / remove_dir_all | 数据根下库文件、`cache/clean`、`.restore-recovery` | 否 |
| db/repo_books.rs | 282、285 | remove_dir_all | `cache/clean/{book_id}`、`cache/thumb/{book_id}`（`checked_book_cache` + `reject_referenced_cache`） | 否 |
| db/repo_books_meta.rs | 189、192 | remove_dir_all | 同上（`reset_quick_workspace`，含 `reject_referenced_cache`） | 否 |
| db/repo_chapters.rs | 255 | remove_file | `resolve_clean_image` 限定的底图文件 | 否；但库处于 Tainted 状态时未核对引用（NM-003） |
| export/export_fs.rs | 242、253-271、289 | remove_file / rename / remove_dir_all | 用户选择的导出目标及其同目录兄弟临时 / 备份文件（`validate_export_output_path` 拒绝书架原件、别名、硬链接、数据目录、非普通文件）；`export-staging/nmv2-export-{uuid}`（UUID + `.owner` 校验） | 否 |
| export/quick_file.rs | 70-71 | write / remove_file | 导出目标同目录临时文件（同一校验） | 否 |
| export/archive.rs | 60 | File::create | `output_path` 的兄弟临时文件 | 否 |
| export/session.rs | 66-70、195 | create_dir(_all) / write | `export-staging/nmv2-export-{sid}/` | 否 |
| export/session_state.rs | 32 | remove_dir_all | 会话 tmp_dir | 否 |
| export/pdf_builder.rs | 144、167 | File::create / remove_file | 暂存成品路径 | 否 |
| pipeline/inpaint_crop.rs | 277-281 | remove_file / rename | `cache/clean/{book_id}/{page_id}.png` 及其临时文件（`checked_clean_target`） | 否 |

其他相关调用：`std::process::Command` 仅 media/reveal.rs:25-49（explorer / open / xdg-open，一次性系统调用，不写盘）；`reveal_book_source` 与 `open_app_subdir` 只启动资源管理器。

## 5. 检查项结论表

共 50 项，通过 32 项，不通过 18 项。判定口径：检查项的规范要求本身没有满足，或存在把该检查项列为维度的 P0 到 P2 问题时记「不通过」；只有 P3，或者只是被其他维度的问题波及时记「通过」，并在依据中列出编号。

### 5.1 R｜规范红线

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| R1 单进程 | 通过 | 生产代码的 `std::process::Command` 仅 media/reveal.rs:25-49（打开文件夹的一次性系统调用）；没有 Python、sidecar、GGUF、llama.cpp 的引用 |
| R2 主程序不含本地 LLM 推理引擎 | 通过 | 本地推理只经 `ort`（受 `cuda` feature 门控）与 `candle`；`http_plugin` 走 HTTP |
| R3 `cuda` 为可选 feature | 通过 | Cargo.toml `default = []`；CPU 与 CUDA 两种 `cargo check --all-targets` 都是 0 warning |
| R4 SQLite 连接规范 | 通过 | pool.rs:26-33 的三条连接路径按序执行 `busy_timeout=15000` → `journal_mode=WAL` → `foreign_keys=ON` → `synchronous=NORMAL`，与 DB_SCHEMA.md §1 逐字一致；写连接只在专用线程；读池为 r2d2；事务内没有推理与网络 IO。写线程的健壮性见 NM-009 |
| R5 `nm://` 与图像传输 | 通过 | 规范列出的四条路由都按主键解析，不接受磁盘路径；`clean` 缓存缺失回退原图；导出图像经 Tauri 2 Raw 二进制 IPC，Rust 端显式拒绝 JSON；前端没有 Base64 载荷。第五条主键路由 `page/{id}/thumb` 与 `require_clean=1` 未列入规范，按文档漂移记 NM-092；缩略图缓存失效见 NM-041 |
| R6 数据目录与备份恢复 | 通过 | 只读写数据根（便携模式为同级 `data/`）；`com.newmanga.desktop` 只出现在注释；单实例锁用 `File::try_lock`；`check_startup` 先于任何建库操作；恢复含 `integrity_check`、结构校验、pre-restore 留底、整代交换与回滚。界面文案见 NM-079、NM-081 |
| R7 凭据 | 通过 | 全部经 keyring（`service = NewMangaV2`，`provider:{id}`、`http_plugin:{task}:{id}`）；回传前端只有 `has_secret`；日志与错误经 secrets 列表脱敏；前端只存于受控输入草稿。删除顺序见 NM-084；测试只读探测见 NM-090 |
| R8 字体 | 通过 | 安装包只含运行库 DLL 与图标，不分发字体；只用系统字体与 `fonts/` 外置字体。族名解析见 NM-045 |
| R9 ReferencedSource 只读 | **不通过** | 全部写、删、移动调用的目标都在数据根或用户选择的导出目标内（见 4.2）；导入入口经 `check_import_source`。例外：`delete_chapter` 删缓存前没有核对引用（NM-003）。映射盘符的行为待验证（NM-040） |
| R10 双独立锁 | **不通过** | 见 4.1：还原笔刷既不检查也不扣除 `inpaint_locked`（NM-001）；流水线自动排版强制覆盖 `manual_edited`（NM-005）；笔刷提交先写文件后检查 `page_locked`（NM-099）；删除章节没有确认就级联销毁全部锁保护的内容（NM-004）。其余写入路径通过 |
| R11 局部重擦 | 通过 | 整卷擦除与单框重擦只替换掩膜区域像素，锁定框加 5px 保护掩膜（inpaint_crop.rs:70-79、brush_inpaint.rs:46-49） |
| R12 应用内删书不删原文件 | 通过 | `delete_book` 只删 `cache/clean/{book_id}` 与 thumb 缓存目录，先经 `checked_book_cache` 与 `reject_referenced_cache`；前端有确认 |

### 5.2 P｜7 阶段流水线

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| P1 `models/` 插件 | **不通过** | `model.json` 契约、SHA-256 校验（流式 64KB，带 mtime 与 size 缓存）、启动扫描注册、缺失或哈希不符时 `weights_ready = false` 都成立；但 `defaults.conf_threshold` 对主力模型不生效（NM-008）。配置上限见 NM-026 |
| P2 四个 Trait | **不通过** | `UpscaleEngine` 的 `defaults.scale` 被丢弃（NM-011）；`DetectorEngine` 的两个实现响应 `set_conf_threshold` 的方式不一致（NM-008）。其余契约一致，单框失败返回 Err |
| P3 检测 | 通过 | 长宽比大于 4.0 时 1152px 切片加 128px 重叠；`in_bubble` 以 text 框自身面积为分母；`onomatopoeia` 映射为 `is_sfx = true`；`sfx_policy` 默认 `skip`。贴边输入的 panic 见 NM-002 |
| P4 OCR | 通过 | v2.5 与 v2.7 路径都可达；批量掩膜防 NaN；批失败回退单框。预处理对齐缺少证明机制，见 NM-097 |
| P5 颜色分析 | **不通过** | 字色、描边色、底色落库；字号被绑定却 SQL 未引用，永不落库（NM-007） |
| P6 术语与模板 | 通过 | 3 套内置模板前后端双保险；术语经 system prompt 注入，解析端有索引白名单。提取时机与健壮性见 NM-032、NM-027、NM-028 |
| P7 翻译 | **不通过** | 超时 clamp(15, 600)；修复链失败即置 failed；VLM 只发 1024px 缩略图；云端预设默认关闭、本地回环预设默认开启；3 到 5 页滑动窗口为固定逻辑。取消不能中止在途请求（NM-006）；429 与 5xx 没有退避重试（NM-029） |
| P8 擦除策略 | 通过 | 默认 `lama`，没有纯色快填；输出只替换掩膜内像素 |
| P9 并行与容错 | **不通过** | 翻译与擦除并行、两路状态独立记录、逐页落库、重试只补未完成分支都成立；退出收尾与启动恢复通过。取消粒度见 NM-006；续跑判定见 NM-033；失败落盘见 NM-034 |
| P10 显存 | 通过 | 推理点持有 `pipeline_lock`，加载在锁外，idle_reaper `try_lock` 失败即跳过；EngineHub 四槽互清。输出上限见 NM-010 |

### 5.3 W｜工作台 / 阅读器 / 导出

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| W1 Undo / Redo | **不通过** | 入栈清单见 4.1.1；笔刷、单框任务、批量排版之后清空撤销栈（NM-016）；跨页上限见 NM-059 |
| W2 合并框与智能断行 | 通过 | 合并与智能断行都是单步入栈、可撤销；避头尾规则在竖排、横排、`cjkLineBreak` 三处一致；RevealSource 只传主键。数值输入见 NM-065 |
| W3 `issue_markers` | 通过 | 阅读器与工作台都可按页或坐标打点，`open` / `resolved` 流转完整。见 NM-056 |
| W4 阅读器记忆 | **不通过** | 按书记忆方向、布局、书签、滚动进度都已实现。并发写覆盖（NM-018）；方向联动（NM-073）；关窗丢失最后一段位置（NM-076） |
| W5 导出 | 通过 | 前端复用 `drawPageRegionsOnCanvas`，预览与成品同源；JPEG 0.92、WebP 0.9；取消会调用 cancel；导出目标经系统保存对话框。见 NM-048、NM-049、NM-069、NM-093 |
| W6 画布 | 通过 | 坐标换算、DPR 上限、缩放边界、ResizeObserver 断开都正确。见 NM-057、NM-062、NM-063 |

### 5.4 S｜安全

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| S1 权限最小化 | 通过 | capabilities 只有 `core:default` 与 `dialog:default`；86 个 command 与注册一一对应；9 个路径入口都有护栏。纵深防御见 NM-052 |
| S2 前端注入面 | 通过 | 没有 `dangerouslySetInnerHTML`、`eval`、`new Function`；CSP `connect-src` 不含外部域 |
| S3 端点校验 | 通过 | 非 http(s)、userinfo、query、fragment、反斜杠、控制字符都被拒绝；`redirect::Policy::none()`；密钥不进 URL |
| S4 日志脱敏 | 通过 | Authorization 与 API Key 经 secrets 列表脱敏；`safe_http_error_summary` 只回显状态码与已知错误码。漫画原文片段入日志见 NM-031 |
| S5 导入安全 | **不通过** | zip slip、解压尺寸上限（图片通道 128MP、64MB）、深度上限 32、符号链接去重都到位。PDF 通道没有资源闸门（NM-014）；ZIP 文件名乱码（NM-013）；导入规模上限（NM-044） |
| S6 `model.json` / `http_plugin` | 通过 | 哈希校验；HTTP 插件响应有 64MB 双上限、超时上限、长度前缀帧协议、宽高与倍率校验 |
| S7 备份恢复信任边界 | 通过 | 包白名单与限额、路径穿越与盘符与 ADS 与保留名拒绝、结构逐项一致、来源摘要绑定、pre-restore 留底。前端核对界面见 NM-079 |

### 5.5 C｜正确性与健壮性

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| C1 运行时崩溃点 | **不通过** | 生产代码的 `unwrap` / `expect` 共 37 处，31 处在测试模块，其余 6 处经逐个阅读都不可达或安全。但 `f32::clamp` 在贴边输入下 panic（NM-002）；张量裸索引（NM-025）；没有 ErrorBoundary（NM-068）；数值输入（NM-065） |
| C2 被吞掉的错误 | **不通过** | NM-015、NM-009、NM-019；另有 NM-027、NM-031、NM-034、NM-037、NM-039、NM-050、NM-054、NM-056、NM-060、NM-067、NM-072、NM-084 |
| C3 异步与并发 | **不通过** | 锁的类型使用合规（`pipeline_lock` 是 tokio Mutex，跨 await 持有合法；std 锁临界区都短）；没有丢失的 JoinHandle。NM-018（并发写）、NM-038（读后写）、NM-006（取消）；async 上下文中的阻塞 IO 见 NM-047、NM-083 |
| C4 前端竞态与泄漏 | **不通过** | addEventListener 与 removeEventListener 各 16 处配对；IPC `listen` 只有一处且 cleanup 正确。NM-017、NM-018；另有 NM-057、NM-062、NM-075 |
| C5 IPC 契约 | 通过 | 前端 86 个 invoke 名与 Rust 注册表零差集；结构体没有 `rename_all`，字段全部 snake_case，前端类型一致；错误以中文字符串回传（由此产生的耦合见 NM-064） |
| C6 监听器与事件风暴 | 通过 | 没有重复注册；`pipeline:progress` 是每页每步的粒度。前端节流见 NM-061 |
| C7 退化输入 | **不通过** | 0 尺寸、空页、单页书、缺字体、缺模型都有防护；但文件名不是 UTF-8 编码的 ZIP 会以乱码入库并打乱页序（NM-013）。其余见 NM-030、NM-035、NM-039、NM-042、NM-044、NM-046、NM-070 |

### 5.6 T｜测试与 CI

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| T1 回归测试质量 | 通过 | 独立测试文件中的 116 个测试全部是行为断言，源码字符串断言 0 处。缺口见 NM-085、NM-086、NM-087、NM-091、NM-098 |
| T2 测试隔离 | 通过（有保留） | 数据目录隔离全部合格（`TempDirGuard` 加 `AppPaths::from_root`；使用真实数据目录的测试已忽略）；mock 服务器全部绑定 `127.0.0.1:0`。保留：两个测试只读探测真实凭据管理器（NM-090）；全局日志目录与并行测试互扰（NM-089）；临时目录清理不可靠（NM-088） |
| T3 CI 守卫有效性 | **不通过** | 计行口径不统计空行（NM-020）；未纳入的门禁与扫描范围（NM-095） |
| T4 对拍套件 | **不通过** | 黄金集 16 页、四类场景齐全；阈值与规范一致；参考实现独立，缺数据时拒绝通过；不进发行包。备选检测器对拍未通过（NM-023）；缺逐字一致率与预处理比对（NM-097）；边缘对比图（NM-096） |

### 5.7 M｜可维护性与文档

| 检查项 | 结论 | 依据与关联问题 |
|---|---|---|
| M1 四个一级页面 | 通过 | NavTab 只有 4 个值；App.tsx 只有四个条件渲染分支 |
| M2 300 行上限 | 通过 | 当前所有文件的 `wc -l` 都不超过 299（守卫口径问题见 NM-020）。死代码见 NM-024、NM-036、NM-051、NM-077；重复逻辑见 NM-043 |
| M3 文档一致性 | **不通过** | NM-022、NM-021、NM-012；另有 NM-078、NM-092、NM-093 |
| M4 依赖与配置 | 通过 | 没有发现未使用的依赖；`tauri.conf.json` 与 `build.rs` 无异常。构建期联网未文档化（NM-094） |

## 6. 覆盖台账

### 6.1 审核范围与完整性核对

- 审核对象是仓库内全部源码、配置与规范文档，共 **289 个文件**：`git ls-files` 的已跟踪文件与未跟踪未忽略文件中，扩展名为 rs、ts、tsx、css、py、mjs、toml、json、yml、html、md 的共 288 个，加 `.gitignore`。
- 不在范围内的只有非人工维护的内容：`package-lock.json`、`src-tauri/Cargo.lock`、Tauri 生成物 `src-tauri/gen/`、`target/`、`node_modules/`，以及二进制文件（DLL、图标、模型权重、黄金集图片）。
- 完整性核对方法：用 `git ls-files --cached --others --exclude-standard` 生成仓库源码清单，与 17 个批次的覆盖清单（取自各批结果文件的 A 节表格）加主审核员的通读清单做差集，**差集为空**。核对时发现 4 个前端配置文件（`index.html`、`tsconfig.json`、`tsconfig.node.json`、`vite.config.ts`）不在任何批次的清单里，已由主审核员补读，均无问题。

### 6.2 通读情况（按批次）

17 个批次由分批审核员通读，每个文件都从第 1 行读到最后一行；另有 19 个文件由主审核员亲自通读。

| 批次 | 范围 | 文件数 | 行数 |
|---|---|---|---|
| B01 | security 与 db 基础层 | 16 | 2724 |
| B02 | db 仓储层 | 16 | 2908 |
| B03 | pipeline | 17 | 3111 |
| B04 | ai 检测、OCR、颜色分析 | 14 | 2327 |
| B05 | ai 擦除、超分、显存 | 10 | 1727 |
| B06 | ai 翻译、模型注册、http 插件、EngineHub | 9 | 1904 |
| B07 | media | 12 | 1944 |
| B08 | export | 11 | 1783 |
| B09 | commands 与 crate 根目录 | 14 | 2004 |
| B10 | Rust 回归测试 A 组 | 15 | 3642 |
| B11 | Rust 回归测试 B 组 | 20 | 3419 |
| B12 | 前端 lib 层与应用入口 | 28 | 3009 |
| B13 | 工作台 A 组 | 20 | 3187 |
| B14 | 工作台 B 组 | 20 | 3223 |
| B15 | 四个一级页面与设置页组件 | 15 | 2509 |
| B16 | 应用外壳、书架、阅读器、导出组件 | 16 | 2356 |
| B17 | tools 与 examples | 17 | 2261 |
| 小计 | | 270 | 44038 |
| 主审核员 | 构建与 CI 配置 8 个（303 行）、规范与文档 6 个（665 行）、重构蓝图 1 个（669 行）、前端入口与配置 4 个（72 行） | 19 | 1709 |
| 合计 | | 289 | 45747 |

### 6.3 按目录汇总

路径省略前缀 `src-tauri/src/`。

| 目录 | 文件数 | 覆盖批次 |
|---|---|---|
| `ai` | 33 | B04、B05、B06 |
| `db` | 29 | B01、B02 |
| 根文件（`lib.rs`、`main.rs`、`logging.rs`、`error.rs`、`state.rs`、`tests.rs`） | 6 | B09、B10 |
| `tests_*.rs` 回归测试 | 34 | B10、B11 |
| `pipeline` | 17 | B03 |
| `media` | 12 | B07 |
| `export` | 11 | B08 |
| `commands` | 9 | B09 |
| `security` | 3 | B01 |
| `src-tauri` 根目录配置（`Cargo.toml`、`tauri.conf.json`、`capabilities/default.json`、`build.rs`） | 4 | 主审核员 |
| `src-tauri/examples` | 1 | B17 |
| `src/components/workbench` | 40 | B13、B14 |
| `src/lib` | 25 | B12 |
| `src/components/settings` | 11 | B15 |
| `src/components/ui` | 5 | B16 |
| `src/components/bookshelf` | 5 | B16 |
| `src/components/reader` | 4 | B16 |
| `src/pages` | 4 | B15 |
| `src` 根文件（`App.tsx`、`main.tsx`、`index.css`） | 3 | B12 |
| `src/components/AppShell.tsx` 与 `src/components/export` | 2 | B16 |
| `tools/model-bench`（不含 README） | 6 | B17 |
| `tools/web-tests` | 8 | B17 |
| `tools` 根文件（`check_pdf_search.py`、`stage_win_crt.mjs`） | 2 | B17 |
| 根目录规范与文档（`AGENTS.md`、`DB_SCHEMA.md`、`MODEL_PLUGIN_SPEC.md`、`README.md`、`SETUP_WINDOWS.md`） | 5 | 主审核员 |
| 根目录前端配置与 `package.json`（`index.html`、`tsconfig.json`、`tsconfig.node.json`、`vite.config.ts`） | 5 | 主审核员 |
| `tools/model-bench/README.md`、`new-manga-refactor-blueprint.html` | 2 | 主审核员 |
| `.cargo/config.toml`、`.github/workflows/ci.yml`、`.gitignore` | 3 | 主审核员 |
| 合计 | 289 | |

### 6.4 未通读的文件

**无。**

### 6.5 工作区完整性自检

审核全程没有执行任何改动工作区或 Git 状态的命令。收尾时重新计算的指纹如下（均不含本报告所在的 `docs/` 目录）：

| 指标 | 开工时 | 收尾时 |
|---|---|---|
| `git status --short` 条目数 | 98 | 98（已跟踪改动 60 + 未跟踪 38） |
| `git status --short` 的 SHA-256 | `a4190687…1e6a0` | 一致 |
| `git diff HEAD` 的 SHA-256 | `774b938c…b13ab` | 一致 |
| 未跟踪文件内容清单的 SHA-256 | `f8ea84af…a196e` | 一致 |
| HEAD | `b792559` | `b792559` |
| 分支 | `main` | `main` |

`git status` 中唯一的新增项是 `?? docs/`，即本报告。已跟踪文件被意外改动的情况：无。

### 6.6 审核过程的可靠性说明

- 分批审核员共上报 104 条问题单。主审核员对每条的代码证据做逐行机械比对：89 条逐行吻合，15 条因注释被转述、证据含省略号或被去掉缩进而需要人工逐行核对，核对后全部成立。
- 裁决结果：丢弃 1 条（多框页底图缺失时单框重擦的保守处理，经追踪是有意设计）；并入其他条目 17 条（同一根因的多处表现）；独立成单 86 条。主审核员另立 13 条（通读配置与规范文档的发现 10 条，追踪子批线索 3 条）。合计 99 条。
- 定级修正 9 条，理由都写在对应条目中：缩略图路由三条由 P2 降为 P3（属文档滞后，不是红线违规）；成品临时文件、覆盖确认、同步哈希、原文入日志、错误边界五条由 P2 降为 P3；删除章节无确认由 P2 升为 P1。
- 一条修复方向被纠正：子批建议给 image crate 换用有损 WebP API，经核对依赖源码该 API 不存在，已改为文档对齐（NM-093）。另一条修复方向经核实不可行并已改写：成品临时文件不能移回 `export-staging`，跨卷重命名在 Windows 上必然失败（NM-048）。
- 审核中 Mimosa 的 PreToolUse 钩子误拦截过一条含 `sed` 的只读查询命令（被判断为写源码）。没有绕过，改用不含 `sed` 的等价只读命令完成。
- 项目所有者确认 7.4 的五项口径之后，主审核员复核了相关代码与两份对拍报告，更正了两处说法。NM-008 原称「换用 RT-DETR 备选时会被全局 0.28 覆盖」，实际上 RT-DETR 不接收全局阈值，用的是自己 `model.json` 里的值；问题单已按事实重写。NM-023 原把「被强制用 0.28」当作框数量差异的可能原因，这个推测不成立，已改为首要排查 `orig_sizes` 的宽高顺序（参考实现传 `(h, w)`，Rust 侧传 `[tw, th]`），并补入了对拍报告的明细。检查项结论表按判定口径复核后，P1、P2、C7 三项由「通过」改为「不通过」。

## 7. 修复派发建议

### 7.1 分组与排序规则

- **冲突组**按「修复时必改的生产代码文件」的交集聚类：同一组内的问题会改到相同文件，必须由同一个 agent 串行处理，或者排好先后。
- 测试文件与文档不参与聚类，但每组都列出了需要同步修改的测试，相关的组之间在 7.3 标注了接触点。
- **R9、R10、R11 类问题排在所在组的最前面**；删除死代码、重构类问题排在所在组的最后。
- 待验证的问题（确信度「待验证」）排在所在组的最后，先按条目里的验证步骤确认，再决定是否修。

### 7.2 冲突组一览

路径省略前缀 `src-tauri/src/`。「组内顺序」一列即建议的处理先后。

| 组 | 名称 | 组内顺序 | 必改文件 | 波次 |
|---|---|---|---|---|
| G1 | 笔刷与擦除底图 | NM-001 → NM-099 | pipeline/brush_ops.rs | 0 |
| G2 | 检测与 OCR 推理 | NM-002 → NM-025 → NM-026 → NM-024 | ai/detector_bbox.rs、detector_rfdetr.rs、detector_rtdetr.rs、ocr_hayai.rs、detector_post.rs | 1 |
| G3 | 数据库仓储与连接池 | NM-003 → NM-007 → NM-009 → NM-037 → NM-038 → NM-039 → NM-040 | db/repo_chapters.rs、repo_regions.rs、pool.rs、repo_books.rs、repo_books_meta.rs、repo_settings.rs、source_guard.rs | 1 |
| G4 | 流水线页面阶段与编排 | NM-005 → NM-006 → NM-029 → NM-032 → NM-033 → NM-034 | pipeline/retypeset.rs、orchestrator.rs、staggered.rs、page_runner.rs、page_stages.rs、commands/pipeline.rs、ai/translate.rs | 2 |
| G5 | 超分与显存 | NM-010 → NM-011 → NM-035 → NM-036 | ai/upscale_ort.rs、inpaint_tiling.rs、idle_reaper.rs | 3 |
| G6 | 媒体导入与 PDF | NM-013 → NM-014 → NM-042 → NM-044 → NM-046 → NM-041 → NM-045 → NM-043 | media/*、src/lib/tauri.ts、src/lib/fontFamily.ts | 3 |
| G7 | 导出 | NM-015 → NM-050 → NM-049 → NM-052 → NM-048 → NM-051 | export/session.rs、session_state.rs、export_fs.rs、archive.rs、quick_file.rs、pdf_builder.rs、types.rs、commands/export.rs、src/components/export/ExportBookModal.tsx、src/App.tsx | 3 |
| G8 | 工作台前端 | NM-016 → NM-017 → NM-053 → NM-054 → NM-064 → NM-065 → NM-055 → NM-056 → NM-060 → NM-061 → NM-063 → NM-066 → NM-067 → NM-058 → NM-059 → NM-057 → NM-062 | src/components/workbench/*、src/pages/WorkbenchPage.tsx | 3 |
| G9 | 书架与阅读器前端 | NM-004 → NM-018 → NM-075 → NM-072 → NM-073 → NM-071 → NM-074 → NM-076 | src/components/bookshelf/*、src/components/reader/* | 1 |
| G10 | 设置页 | NM-019 → NM-080 → NM-081 → NM-079 → NM-078 → NM-077 | src/pages/SettingsPage.tsx、src/components/settings/*、src/components/ui/ConfirmDialog.tsx | 1 |
| G11 | commands 层 | NM-084 → NM-082 → NM-083 | commands/settings.rs、settings_validation.rs、books.rs、chapters.rs | 1 |
| G12 | AI 翻译与日志 | NM-031 → NM-027 → NM-028 → NM-030 | ai/translate_parse.rs、glossary.rs | 1 |
| G13 | 文档与规范 | NM-022 → NM-012 → NM-008 → NM-021 → NM-092 → NM-093 → NM-094，并承接 NM-023 的文档部分 | DB_SCHEMA.md、AGENTS.md、MODEL_PLUGIN_SPEC.md、README.md、SETUP_WINDOWS.md、tools/model-bench/README.md、package.json、src-tauri/tauri.conf.json、tools/stage_win_crt.mjs | 5 |
| G14 | CI | NM-020 → NM-095 | .github/workflows/ci.yml | 1 |
| G15 | 对拍工具与前端测试 | NM-023 → NM-097 → NM-096 → NM-098 | tools/model-bench/*、src-tauri/examples/model_bench_export.rs、tools/web-tests/* | 4 |
| G16 | Rust 回归测试 | NM-091 → NM-090 → NM-089 → NM-087 → NM-086 → NM-085 → NM-088 | tests_*.rs、tests.rs、ai/registry.rs | 4 |
| G17 | 前端基础库 | NM-068 → NM-069 → NM-070 | src/main.tsx、src/lib/exportSinglePagePng.ts、src/lib/textExchange.ts | 1 |

NM-047 拆在两组里：`commands/pipeline.rs` 与 `pipeline/page_runner.rs` 的两处归 G4，`commands/export.rs` 的一处归 G7。NM-012 已确认只改文档，整体归 G13；`staggered.rs` 里的一处注释由 G4 的 agent 顺手改。NM-008 已确认只改文档与文案：文档归 G13，`PipelineDefaultsCard.tsx` 与 `WorkbenchTranslationAdvanced.tsx` 里各一句说明分别由 G10、G8 的 agent 顺手改。

### 7.3 波次与跨组接触点

| 波次 | 组 | 说明 |
|---|---|---|
| 0 | G1 | 只有 P0 与同文件的一条 P3，单独一个 agent，最先做完并单独提交 |
| 1 | G2、G3、G9、G10、G11、G12、G14、G17 | 这 8 组的文件互不相交，可以并行。P1 的 NM-002、NM-003、NM-004 都在这一波 |
| 2 | G4 | 等 G3 合入后再开始，避免 `page_stages.rs` 冲突 |
| 3 | G5、G6、G7、G8 | G5、G6、G8 互不相交；G6 与 G7 共享 `src/lib/tauri.ts`（NM-041 与 NM-052），两组串行，先 G6 后 G7，或者把 NM-052 挪到最后 |
| 4 | G15、G16 | 在对应的生产代码修复之后进行，同步更新被修复改变的断言（NM-005、NM-011、NM-030 都会让现有测试的断言失效） |
| 5 | G13 | 等代码口径都定下来之后统一修订文档，避免改两遍 |

跨组共享文件的约定：

| 文件 | 涉及的组 | 约定 |
|---|---|---|
| `src-tauri/src/pipeline/page_stages.rs` | G3（NM-007 核对调用方）、G4（NM-034） | 只由 G4 的 agent 修改；NM-007 只改 `repo_regions.rs` |
| `src-tauri/src/commands/pipeline.rs`、`pipeline/page_runner.rs` | G4、G7（NM-047） | 归 G4；G7 只改 `commands/export.rs` |
| `src-tauri/src/ai/translate.rs` | NM-006 与 NM-029 | 同在 G4，组内串行 |
| `src-tauri/src/ai/detector_rtdetr.rs` | G2（NM-026）、G15（NM-023） | 两组串行：第 1 波由 G2 加配置上限，第 4 波由 G15 做对拍修复（改代码并重跑对拍） |
| `src/lib/tauri.ts` | G6（NM-041）、G7（NM-052） | 两组串行，见 7.3 |
| `src-tauri/src/logging.rs` | G16（NM-089） | 排在第 4 波，晚于 G12 |
| `src-tauri/src/db/repo_workbench_sync.rs` | G8 的 NM-064（改后端错误码） | G3 不改这个文件，没有并行冲突 |
| `MODEL_PLUGIN_SPEC.md`、`README.md`、`SETUP_WINDOWS.md` | G13 内部的 NM-012、NM-021、NM-022、NM-023、NM-092、NM-094 | 只由 G13 的 agent 修改 |

### 7.4 项目所有者已确认的口径（2026-12-08）

下面五项已由项目所有者确认，修复 agent 按此执行，不要在这里停下来询问。对应问题单的「修复方向」已经同步改写。

| # | 事项 | 决定 | 落地方式 |
|---|---|---|---|
| 1 | NM-012 空闲释放的默认值 | **保留 300 秒** | 只改文档：MODEL_PLUGIN_SPEC.md §4 改为默认 300 秒，staggered.rs:199-200 的注释同步。代码与测试不动 |
| 2 | NM-005 流水线结束后的自动排版 | **保护手动调过的气泡** | 流水线入口改为 `apply_typeset_to_page(.., false)`，只排版 `manual_edited = 0` 的框；不增加运行前的确认 |
| 3 | NM-008 检测阈值 | **不改检测逻辑，改文档** | 文档如实写明现状：主力模型由全局阈值（缺省 0.28）覆盖 `model.json` 的值；备用模型不受全局阈值影响，以 `model.json` 为准（缺省 0.35）。设置页与工作台的阈值输入处注明「仅对主力模型生效」 |
| 4 | 修改三份规范文档 | **授权，限定范围** | 允许修复 agent 修改 `AGENTS.md`、`DB_SCHEMA.md`、`MODEL_PLUGIN_SPEC.md`，但只限修正与代码不一致的事实描述（涉及 NM-008、NM-012、NM-021、NM-022、NM-092、NM-093），不得改变规则本身的含义。`README.md`、`SETUP_WINDOWS.md`、`tools/model-bench/README.md` 可以正常修改 |
| 5 | NM-023 备用检测器 RT-DETR-v2 | **修到对拍达标** | 按 NM-023 的修复方向：先核对阈值与参考实现一致，再修正 `orig_sizes` 的宽高顺序并重跑对拍，然后处理框数量差异；需要带 CUDA 的开发环境和模型文件。达标之前，文档先标注「实验性，对拍未通过」 |

两点说明：

- 第 3 项是在「两个检测器都由全局阈值控制」的前提下确认的。复核后发现备用模型实际上不接收全局阈值（见 NM-008）。上面的落地方式按「不改变现有行为」处理，也就是文档分别写明两个检测器的现状。如果希望备用模型也服从全局阈值，需要改代码，而且会让它偏离参考实现使用的 0.35，与第 5 项的达标冲突，做之前要先解决这一点。
- 第 5 项与第 3 项相关：备用模型用的是 `model.json` 里的阈值，不是全局的 0.28，所以框数量差异不能指望换阈值来解决，只能逐框比对置信度。

### 7.5 每组的交付门禁

- 每次修改后执行 `cargo check --manifest-path src-tauri/Cargo.toml --all-targets` 与 `npm run typecheck`（AGENTS.md §6 的要求）。
- 改到 Rust 代码的组再跑 `cargo test --manifest-path src-tauri/Cargo.toml --lib`；改到前端的组再跑 `npm run test:web`；改到 `cuda` 门控代码的组再跑 `cargo check --manifest-path src-tauri/Cargo.toml --features cuda --all-targets`。
- 单个源码文件不超过 300 行。当前已有多个文件接近上限（例如 `src/components/settings/ProvidersSection.tsx` 294 行、`src-tauri/src/commands/pipeline.rs` 283 行、`src/lib/tauri.ts` 281 行），新增逻辑应拆到新文件；新增测试建议放进新的测试文件（例如 NM-091 的 `tests_lock_translation.rs`）。
- 涉及锁的修复（G1、G3、G4、G8、G9）以第 4.1 节的矩阵作为回归清单：矩阵中每一行在修复后仍应是「通过」，原来「不通过」的行要变成「通过」。
