# 第 6 节遗留问题处理日志（fix-section6-20261211）

> 依据：`docs/audit/fix-all-20261208.md` 第 6 节「修复过程中新发现、但不在本次范围内的问题」（N1–N47）。
> 基线：`main` / `origin/main` 一致，HEAD `4364f5d`，开工时工作区干净。
> 原始处理范围为第 6 节条目。独立全量审核的后续处置见 [§7](#7-独立全量审核后续处置)。

## 1. 概览

第 6 节共 48 行（N1–N47，N32 有两行），本轮处置如下：

| 处理方式 | 行数 | 编号 |
|---|---|---|
| 本轮已修复 | 21 | N1、N2、N6、N7、N10、N12、N14、N15、N19、N21、N22、N23、N25、N27、N29、N31、N32（补充）、N35、N36、N38、N42 |
| 核实后无需修改 | 1 | N26 |
| 已处理完（沿用旧日志 / 之前的提交，本轮未动代码） | 11 | N24、N28、N33、N34、N39、N40、N41、N44、N45、N46、N47 |
| 保持现状（已结案） | 6 | N8、N11、N13、N17、N20、N32（`LOG_TEST_LOCK` 那一行） |
| 不改代码（照旧日志结论） | 8 | N3、N4、N5、N9、N16、N18、N30、N37 |
| 不改代码（环境限制，人工确认） | 1 | N43 |
| **合计** | **48** | N1–N47 加 N32 补充那一行 |

> N32 在旧日志里是两行。第 80 行附近涉及 `errors.jsonl` 第一行断言和 `LOG_TEST_LOCK`，计入「保持现状」。第 157 行的注释与 N6 是同一处，另计一行「本轮已修复」。
> N1 与 N36 的原推荐（加 `tiling_ratio` 上限 64、`bundle.targets` 改 `["nsis","msi"]`）已按你的后续指示落地，见下方「本轮期间的追加处置」；N29 的辅助指标与 N31 的对拍复跑同样已落地。

**本轮期间的追加处置（你确认后由另一 agent 执行）**

| 编号 | 结果 | 说明 |
|---|---|---|
| N1 | 已修复 | `detector_rtdetr.rs` 新增 `resolve_tiling_ratio`：`dynamic_tiling_ratio` 只接受 `1.5..=64`，越界或非数值回退默认 `4.0`。新增测试 `invalid_rtdetr_tiling_ratio_falls_back_to_default`（`tests_audit_fixes/g2_detector.rs`） |
| N36 | 已修复 | `tauri.conf.json` 的 `bundle.targets` 由 `"all"` 改为 `["nsis","msi"]`（Windows 上产物相同，便携版仍走 `--no-bundle`） |
| N29 | 已修复 | 保留辅助指标，另补「Rust 侧缺输出时两个辅助字段为 `null`」的用例 `test_missing_rust_output_reports_unknown_unmatched_ref`；`passed` 判定未改 |
| N31 | 已修复 | 方案改为「采集真正入模的张量」而不是把参考侧挪到 CPU：`run_reference_detector` 在模型调用前收张量、推理计时结束后写盘，PyTorch 侧保留 GPU 预处理。复跑结果：16 页框数一致（各 159）、恢复版与原 GPU 基线置信度最大差 `0`、13 张整页入模张量与 Rust 最大差 `1.7136e-4`（`13/13` 低于 `2e-3`），耗时差 `-0.26%`。详见 [§6.2](#62-n31-恢复-gpu-预处理后的复跑) |
| N27 | 已修正为更强方案 | 首次修复用「组件内缓存上一次提交的行」，桌面验收发现快速连点时第二个按钮仍被执行禁用逻辑拦掉。追加改为「队列内 apply 函数」：`handleUpdateRegion(region, apply?)` 在入队时以队列里的最新行求值，`useInspectorDraft` 的草稿也走同一入口；另把 `update_region` 改为异步命令 + 阻塞线程池，避免等 SQLite 写锁时卡住界面。新增组件级回归（`useRegionEdits.test.tsx` 的 `保存译文时连点竖排和居中…`） |

**门禁结果（最终一轮，`bash /tmp/nm-fix-tools/final-gate.sh`）**

| 步骤 | 结果 |
|---|---|
| `cargo check --all-targets` | 通过，0 warning / 0 error |
| `cargo check --features cuda --all-targets` | 通过，0 warning / 0 error |
| `cargo test --lib` | **231 passed / 0 failed / 2 ignored**（基线 224，本轮新增 7） |
| `npm run typecheck` | 0 错误（现在包含 `tools/web-tests/hooks` 与 `tools/web-tests/ui`） |
| `npm run test:web` | `node --test` 74 / 74；vitest 54 / 54（基线 72 + 51） |
| 对拍工具单测 | `Ran 31 tests / OK` |
| 行数守卫 | 351 个文件，全部 ≤ 300 行 |

各组分段门禁的中间数字见第 2 节每组末尾。

**N19 / N21 追加验证**

- `cargo check`、`cargo check --features cuda --all-targets`、`npm run typecheck` 均通过。
- `cargo test --lib` 通过，233 通过、0 失败、2 忽略。`g7_export.rs` 覆盖无效令牌与重放、选择目标后新建文件、同长度同修改时间的文件替换、暂存后改写、正常覆盖及拒绝时的暂存清理。
- `npm run test:web` 通过，Node 74 项、Vitest 54 项。

## 2. 逐条结果表

### 第 1 组：健壮性与功能缺陷

| 编号 | 结果 | 改动文件 | 新增测试 | 验证方式 | 备注 |
|---|---|---|---|---|---|
| N2 | 已修复 | `db/repo_chapters.rs`、`pipeline/inpaint_crop.rs`、`tests_audit_round3.rs`、`tests_inpaint_quality.rs`、`tests_phase1_2_audit.rs`、`tests_phase2_fixes.rs` | `g17_section6.rs`：`delete_chapter_removes_orphan_clean_file_not_referenced_by_pages`、`clean_write_refuses_after_page_deleted` | `cargo test --lib g17_section6` → 6 passed | 竞态是双向的，两处一起改才成立：(1) 删章节除了删 `pages.clean_image_path` 记着的文件，再按确定路径 `cache/clean/{book_id}/{page_id}.png` 补删一遍，覆盖「文件已落盘、路径还没入库」的中间态；(2) `save_clean_png_atomic` 与删方共用同一把 `lock_source_commit`，锁内先确认页还在再落盘，页已删除时返回「页面已被删除，放弃写入擦除底图」。**行为变化**：擦除落盘多一次库查询；页在擦除过程中被删掉时，该页的擦除会以这条错误结束（此前会写出孤儿文件）。4 个既有测试原先用虚构的 book/page id 直接调擦除，现补上真实页记录 |
| N7 | 已修复 | `pipeline/page_runner.rs`、新增 `pipeline/page_state_writes.rs`、`pipeline/mod.rs` | 无（行为是记日志，日志在进程级全局目录，见备注） | `cargo check --all-targets` 通过；grep 确认 4 处丢弃点已全部消除 | 旧日志写「3 处」，按实际代码是 4 处：`run_single_page` 里页解码失败后的 `mark_page_failed`（86 行）、翻译失败状态 `update_page_translate_result`（216 行）、擦除失败状态 `update_page_inpaint_result`（265 行，原先在闭包内丢弃）、部分 OCR 失败 `mark_partial_ocr_failure`（278 行）。写库结果统一经新增的 `page_state_writes.rs` 记账，失败时记 `pipeline/state_write`（含页 id、阶段、错误），返回语义不变（仍是原来的错误返回）。`page_runner.rs` 改动后曾到 317 行，已按职责拆出「记账」模块，现 299 行。日志断言属全局日志目录，与既有日志测试共享 `LOG_TEST_LOCK`，没有为本条新增测试 |
| N10 | 已修复 | `media/pdf_budget.rs`、`media/pdf_geometry.rs` | `g17_section6.rs`：`pdf_content_stream_gate_accepts_normal_single_image_page`、`pdf_content_stream_gate_rejects_oversized_stream_before_decompress`、`pdf_content_stream_gate_rejects_decompressed_output_above_cap`、`pdf_single_image_import_still_succeeds` | `cargo test --lib g17_section6` → 6 passed | lopdf 0.34 没有带上限的解压 API，`get_page_content` 是完整解压后才返回；`flate2` 不是直接依赖，约束 6 不允许新增，所以采用「前置压缩长度闸门」：单页内容流条数 ≤ 64、压缩长度累计 ≤ 64KB、解压输出累计 ≤ 1MB，另给 `Do` 次数设 16 次中途上限（真正判定仍是「恰好一次」）。前置压缩长度上限把最坏解压分配限制在 64KB × 1032 倍（Deflate 极限，与 `pdf_budget.rs` 既有口径一致）。正常单图页内容流只有几十字节，闸门余量在千倍以上。新函数 `read_page_content_bounded` 放在 `pdf_budget.rs`（`pdf_geometry.rs` 已 296 行，无处安放） |
| N15 | 已修复 | `export/session.rs`、`export/pdf_font.rs`、`ai/http_plugin.rs`、`pipeline/mask_utils.rs` | 无新增（`decode_bounded` 的 128MP 预检与超限拒绝已有 `g6_media.rs::decode_bounded_rejects_oversized_declared_size` 覆盖） | grep `load_from_memory` 在生产代码零命中；`cargo test --lib` 通过 | 4 处统一改走 `media::image_limits::decode_bounded`。原错误文案保留（`解码待超分导出页失败` 等），只是内层多了「位图尺寸无效或超过解码上限」。**行为变化**：4 条路径上声明尺寸 > 128MP 或文件头不可识别的图，现在在解码前就被拒绝（此前由 image 库默认 512MiB 分配上限兜底） |
| N38 | 已修复 | 新增 `commands/registry_snapshot.rs`、`commands/mod.rs`、`commands/pipeline.rs` | 无（要 `AppState`，与既有 `snapshot_registry` 一样无自动化测试） | `cargo check --all-targets` 通过；5 个调用方改为从新模块取 | 旧写法是两个命令同时遇到空清单时各自扫描、各写回一次。现在多一道进程级 `tokio::sync::Mutex`：第一个扫描，第二个等它扫完、写完注册表后直接读结果，不再重复读所有权重做 SHA-256。**行为变化**：并发兜底扫描从「各扫一遍」变为「只扫一次」。函数从 `commands/pipeline.rs` 搬到新模块（该文件 298 行，放不下），`commands/pipeline.rs` 保留 `pub(crate) use` 转出，`commands/export.rs` 的导入路径不变 |

**第 1 组门禁**：`cargo check --all-targets` 0 warning / 0 error；cuda check 通过；`cargo test --lib` 230 passed / 0 failed / 2 ignored（+6）；typecheck 0 错误；`test:web` 72 → 75、vitest 51；对拍单测 28 / OK；行数守卫 349 个文件全部 ≤ 300 行。

### 第 2 组：工作台交互

| 编号 | 结果 | 改动文件 | 新增测试 | 验证方式 | 备注 |
|---|---|---|---|---|---|
| N22 | 已修复 | `useWorkbenchState.ts`（`stepRegion`） | 无（`whenIdle` 的排队行为已有 `workbenchActivity.test.ts` 用例） | `npm run typecheck` 通过；手动验证见第 4 节 | 与 NM-055 的 `setActivePageIdx` 改成同一写法：保存或单框任务进行中 `await whenIdle()` 后继续，不再静默丢弃 Tab / Alt+方向键。没有改 `flushInspector()` 的时序 |
| N23 | 已修复 | `numericInput.ts`、`WorkbenchTranslationSettings.tsx` | `tools/web-tests/section6Frontend.test.ts`：`清空或非数字的设置项输入保持原值，不落成下限` | `node --test tools/web-tests/section6Frontend.test.ts` → 3 passed | 选了「清空即保持原值」这一档（与 `NumericStepperInput` / `resolveStepperInput` 的既有口径一致），不是「回退到 fallback」：清空后失焦，输入框与设置都保持原值，不写库。新增纯函数 `resolveSettingNumber`；三个调用点（字号、行间距、描边宽）共用。**行为变化**：清空字号输入框不再把设置改成 8 |
| N25 | 已修复 | `IssueMarkersPanel.tsx` | 无（组件行为，需 jsdom 渲染；该面板没有现成组件测试文件） | `npm run typecheck` 通过；手动验证见第 4 节 | 加 `submitting` 状态：提交未返回时再按 Enter / 点按钮直接忽略，按钮同时置灰。另补 `e.nativeEvent.isComposing` 判断——输入法组合中确认候选词的 Enter 不再当成提交（修复前这一条也会误建打点） |
| N14 | 已修复 | `lib/fontFamily.ts` | `section6Frontend.test.ts`：`旧版本保存的系统字体文件名 stem 能被还原成当前族名` | `node --test` → 3 passed | 只做旧值兼容，不改新值解析：新增 `resolveLegacySystemFontFamily`，按系统字体的 `filename` stem（不分大小写）找回对应字体并返回当前族名；同时兜住内置映射表里的小写文件名（如 `msyh`）；都不命中时原样返回。`resolveRegionFontFamily` 在自定义字体匹配之后、拼 CSS 栈之前调用它。**行为变化**：旧数据里是文件名 stem 的气泡，现在能显示成正确字体（而不是回退默认字体） |
| N27 | 已修复（两轮，最终采用队列内 apply） | `RegionInspector.tsx`、`regionPatch.ts`（改为类型 + `composeRegionPatch`）、`useRegionEdits.ts`、`useInspectorDraft.ts`、`WorkbenchRightPanel.tsx`、`src/pages/WorkbenchPage.tsx`、`src-tauri/src/commands/workbench.rs` | `tools/web-tests/hooks/useRegionEdits.test.tsx`：`保存译文时连点竖排和居中，最终写入三项修改（提前失焦：%s）` | vitest 通过；桌面验收见 §6.3 / §6.4 | 先确认可触发。**第一轮**用「组件内缓存上一次提交的行」修掉「后一次带着旧值覆盖前一次」，桌面验收发现新问题：保存期间点第二个排版按钮会被禁用逻辑拦掉，点击丢失。**第二轮**改为把修改以 `apply(latest)` 形式入队：`handleUpdateRegion(region, apply?)` 在真正提交前用队列里的最新行求值，`useInspectorDraft` 的防抖草稿也走同一入口，因此三个修改（译文 + 竖排 + 居中）按顺序合并、互不覆盖。同时把 `update_region` 改为 `async` + `spawn_blocking`：同步命令在等 SQLite 写锁时会阻塞界面，导致按钮点了没反应。保存期间排版按钮保留可用（`canQueueLayout`），整页锁定与结构编辑仍按原规则拦截。§6.3 的首轮「快速操作未通过」记录保留在此，§6.4 为最终结果 |
| N26 | 核实后无需修改 | 未改 | 无 | 代码核对 | 三条路径的实际结果一致：系统字体名对不上时浏览器回退到 `font-family` 栈里的下一个字体，与外置字体加载失败后回退的结果相同（都落到 `resolveRegionFontFamily` 的 fallback 栈）。差别只在「有没有提示」。按任务约定「不校验时的实际结果与校验路径一致就只记录不改」处理。**未覆盖的差异**：外置字体失败会提示，系统字体名写错则静默——真实硬件的字体名匹配无法在本环境验证 |

**第 2 组门禁**（当组做完时）：`cargo test --lib` 230 / 0 / 2 ignored；typecheck 0 错误；`test:web` 75（node）+ 51（vitest）；对拍单测 28 / OK；行数守卫 349 个文件全部 ≤ 300 行。N27 第二轮（队列内 apply）与 N25 组件测试在此之后追加，最终数字见第 1 节。

### 第 4 组：注释、文档、配置

| 编号 | 结果 | 改动文件 | 验证方式 | 备注 |
|---|---|---|---|---|
| N35 | 已修复 | `MODEL_PLUGIN_SPEC.md` 第 6 行 | 与 `db/paths.rs::resolve_default` 对照 | 见第 3 节「规范文档改动清单」。同文件第 131 行本来就写的是 `data\cache\clean\...`，与代码一致，未动 |
| N6、N32（补充） | 已修复 | `src-tauri/src/tests_logging_and_fixes.rs` 第 157 行注释 | 注释与 `translate_parse.rs` 的日志键逐项对照 | 见第 3 节。断言本身未改 |
| N32 | 保持（已结案） | `src-tauri/src/tests.rs`（仅加注释） | 原轮 `cargo test --lib` 通过，复核对照 `logging.rs` | 测试日志目录按线程隔离。保留 `LOG_TEST_LOCK` 和此前补充的注释 |

**第 4 组门禁**：全部通过（数字同第 2 组）。

### 第 5 组：测试与对拍工具

| 编号 | 结果 | 改动文件 | 新增测试 | 验证方式 | 备注 |
|---|---|---|---|---|---|
| N42 | 已修复 | `package.json`、新增 `tsconfig.tests.json`、`tools/web-tests/hooks/useRegionEdits.test.tsx`、`tools/web-tests/ui/regionStyleFields.test.tsx` | 无新增（扩大了既有检查范围） | `npx tsc --noEmit -p tsconfig.tests.json` → 0 错误；`npm run typecheck` 通过 | 先验证再改，查出了 3 个真实类型错误：`expect(actual).toEqual(expected, msg)` 与 `expect(x).toBe(y, msg)` 的第二参数在 vitest 里不存在（消息要写成 `expect(actual, msg)`），3 处都是「到上限 / 下限」的提示文案。修正为 `expect(actual, msg).toBe(...)` 形式，断言行为不变。新配置只包含 `src` + 两个测试目录，**不含 `vitest.config.ts`**：那里用了 `node:path` 与 `__dirname`，而仓库没有 `@types/node`（约束 6 不允许新增依赖）。`typecheck` 脚本追加第二步，第一步（`src`）不变 |
| N29 | 已修复（辅助指标，判定未改） | `tools/model-bench/bench.py`、`test_bench.py`、`README.md` | `test_no_reuse_of_prediction` 追加两条断言；新增 `test_missing_rust_output_reports_unknown_unmatched_ref` | 对拍单测 31 / OK | 新增 `mean_iou_matched`（只对已匹配框求均值，无匹配为 `null`）与 `unmatched_ref`（未匹配参考框个数）。`mean_iou` 与 `passed` 口径未动；README 写明两个辅助字段只用于读报告。Rust 侧缺输出时两个辅助值均为 `null`（有专门用例固定） |
| N31 | 已修复（改为采集真实入模张量） | `rfdetr_pt_loader.py`、`gen_pytorch_ref.py`、`detector_preprocess.py`、`test_rfdetr_capture.py` | `test_rfdetr_capture.py`（CPU 替身，不加载真实权重） | 16 页 GPU 检测对拍，13 页逐元素校验 | **方案变更**：原计划把参考侧缩放挪到 CPU（改动最小但会引入两侧设备差异），实际改为「参考侧继续在 GPU 预处理，但把真正送进模型的张量采集出来比对」——这才是「逐像素对齐」真正要验的东西。验证结果：16 页框数一致（各 159），恢复版与原 GPU 基线置信度最大差 `0`，13 张整页入模张量与 Rust 最大差 `1.7136e-4`（`13/13` 低于 `2e-3`），耗时差 `-0.26%`。详见 §6.1（CPU 试验）与 §6.2（恢复 GPU 后复跑） |
| N43 | 不改代码 | 未改 | — | — | jsdom 不支持 `<dialog>` 的 `showModal` / `close`，只能做最小替身；模态性、焦点陷阱、置顶显示需人工确认。结论同旧日志 |

**第 5 组门禁**（当组做完时）：typecheck（含新范围）0 错误；`test:web` 75 + 51；对拍单测 28 / OK；行数守卫 349 个文件全部 ≤ 300 行。N31 的方案改为采集真实入模张量后，对拍单测增至 31 个，最终数字见第 1 节。

### 第 6 组：审核报告自身的描述偏差（不改代码）

| 编号 | 结果 |
|---|---|
| N3 | 已对照，结论同旧日志（`nm://` 底图路由在缓存缺失时回退原图，验收场景不会出现） |
| N4 | 已对照，结论同旧日志（`parse_json_failed` 实际带 `cleaned_preview` 与 `cleaned_len`） |
| N5 | 已对照，结论同旧日志（`tests_audit_round3.rs` 的断言验证的是 Number，修复后仍成立） |
| N9 | 已对照，结论同旧日志（汇总项，指向 N4、N5 与旧日志 5.3 节） |
| N16 | 已对照，结论同旧日志（`media/reader.rs` 无 `load_from_memory`，实际是 `thumb.rs` 与 `pdf_raster.rs`） |
| N18 | 已对照，结论同旧日志（`build_searchable_pdf` 全库无调用，测试调的是 `_to_file`） |
| N30 | 已对照，结论同旧日志（`orig_sizes` 宽高顺序没写反；5 页里 3 页是漏检记 0 拉低的） |
| N37 | 已对照，结论同旧日志（NM-047 在各组问题单序列里缺失，上次漏做后补上） |

### 已处理完（本轮未动代码）

| 编号 | 处理依据 |
|---|---|
| N24 | 旧日志已标「第二轮已修」（`RegionStyleFields.tsx` 五处 min/max 改为引用后端值域） |
| N28 | 旧日志已标「第二轮已修」（`plugin_with` 可注入凭据读取，D17） |
| N34 | 旧日志已标「第二轮已修」（两个检测器各抽出 `build_input_tensor`） |
| N39 | 旧日志已标「第二轮已修」（改为调用同一个 `build_input_tensor`） |
| N41 | 旧日志已标「第二轮已修」（`drainQueue` 改多轮排空） |
| N45 | 旧日志已标「第二轮已修」（`LogDirGuard` 共用 `remove_dir_with_retry`） |
| N46 | 旧日志已标「第二轮已修」（对比图外接框取两侧并集） |
| N40 | 旧日志未标，实际已由 `5c043ec` 修复（全局默认值行高/描边宽改为引用 `TYPESET_DEFAULT_RANGES`，`typesetDefaultRanges.test.ts` 固定数值） |
| N47 | 旧日志未标，实际已由 `3d7eb6d` 修复（主力检测器预处理门槛按实测收紧到 `2e-3`） |
| N44 | 旧日志未标，统计口径已在第二轮日志里更正（`nm` 前缀 25436 个 / 58.2 GB，其中测试目录 `nmv2-*` 22435 个 / 13.6 GB） |
| N33 | 旧日志未标，V61 已清理（结论为「残留目录按口径统计，清理需用户确认」；本轮未再清理，见第 4 节） |

> N33 / V61 的现状：日志里记录的是「清理需要用户明确同意」。本轮没有执行任何清理（约束 5：不读写真实数据目录，测试残留目录也不属于本轮授权范围）。如果仍需清理，请在答复里明确。

## 3. 规范文档改动清单

本轮只改了一处规范文档（N35），属于「修正与代码不一致的事实描述」，未改变任何规则含义。

**`MODEL_PLUGIN_SPEC.md` 第 6 行**

- 修改前：`默认位于 %APPDATA%\NewMangaV2\models\（便携模式位于程序同级 models\），启动时由 src-tauri/src/ai/registry.rs 自动扫描注册：`
- 修改后：`默认位于 %APPDATA%\NewMangaV2\models\（便携模式位于程序同级 data\models\），启动时由 src-tauri/src/ai/registry.rs 自动扫描注册：`
- 依据：`src-tauri/src/db/paths.rs::resolve_default` 在 `portable.flag` 存在时返回 `from_root(exe_dir.join("data"), true)`，模型目录即 `data/models`。同文件第 131 行原本就写作 `data\cache\clean\...`，改后两处一致。

**注释类改动（非规范文档，列在这里便于复核）**

| 文件 | 修改前 | 修改后 |
|---|---|---|
| `src-tauri/src/tests_logging_and_fixes.rs` 第 157 行 | `// 5. 彻底畸形文本返回原错误并在 errors.jsonl 记录 raw_preview` | `// 5. 彻底畸形文本返回原错误并在 errors.jsonl 记录 cleaned_preview（截到 200 字符；raw_preview 键已去掉）` |
| `src-tauri/src/tests.rs` 第 19–20 行 | `/// 进程级全局日志目录的测试互斥锁：切换日志目录或断言日志内容的测试都要持有它` | 追加：`。NM-089 改成按线程隔离日志文件后，日志断言已不依赖执行顺序，这把锁只剩保险作用（N32，保留不删）` |

## 4. 待我验证清单

| 编号 | 条目 | 操作 | 预期 |
|---|---|---|---|
| W1 | N2 | 在一页正在擦除时尝试删除它所在的测试章节，作业结束后再删除 | 桌面拒绝在途删除。擦除结束后删除章节，页记录与底图消失，源图保持原样。落盘和删除的交错顺序另由 Rust 回归覆盖。见 §6.4 |
| W2 | N22 | 改一个气泡的译文后立刻按 Tab / Alt+方向键 | 保存完成后跳到下一个气泡，操作不被丢弃。已验收，见 §6.4 |
| W3 | N23 | 在「文字设置」里把字号输入框清空后点别处 | 输入框与设置都保持原值，不会变成 8。已验收，见 §6.4 |
| W4 | N25 | 问题打点面板里连按 Enter 5 次 | 只创建一条打点；用中文输入法确认候选词不会误建。已验收，见 §6.4 |
| W5 | N14 | 用旧版本导出的气泡（`font_family` 是文件名 stem）打开工作台 | 气泡按原来的系统字体显示，而不是默认字体。已验收，见 §6.4 |
| W6 | N27 | 改译文后在保存期间快速连点「竖排」「居中」 | 译文、竖排和居中均保存，刷新后仍可读回。已验收，见 §6.4 |
| W7 | N31 | 已按授权重跑主力检测器 GPU 对拍 | 恢复 GPU 后 13 页实际入模张量全部低于 `2e-3`，框数、置信度和耗时见 §6.2 |
| W8 | N33 / V61 | 已按授权清理 | 清理前实测：`nmv2-*` 已是 0 个（此前已被清过），只剩 3 个 `nmv2_fix_log_fix-g3-corrupt_*`（含 `db/writer_panic` 测试日志，共 357 字节），已删除。清理后 `%TEMP%` 下 `nmv2-` / `nmv2_` 前缀目录为 0。其余 `nm-*` 目录（约 43.7 GB）是其他会话的构建与工作目录（含 `cargo` / `npm-cache` / `target`），按旧日志口径不动。另有 2581 个空目录（`nm-d4-*` / `nm-tile-*`，每个只含一个空 `allowed` 子目录，0 字节），项目代码里查不到来源，未在 V61 授权范围内，未删 |

## 5. 处置结论与未完成事项

### 5.1 逐项结论与待决定事项

| 编号 | 状态 | 依据或待决定事项 |
|---|---|---|
| N1 | 已按确认落地 | `tiling_ratio` 上限 64 已加（`resolve_tiling_ratio`），越界回退默认 `4.0`；有单测。原本「会影响极端长图切片」的顾虑依然成立：`h/w > 64` 的图不再整图缩放，而是按 1152px 切片 |
| N8 | 保持（已结案） | 沿用 D6。`filter_confirmed_glossary` 只纳入已确认术语，自动提取的术语在人工确认后随下次翻译生效。 |
| N11 | 保持（已结案） | 沿用有效且通过字符范围检查的 UTF-8 优先、再按 CP932（Shift-JIS）与 GBK 启发式试解的规则。纯半角片假名和恰好组成合法 UTF-8 的 CP932 字节仍可能误判。CP949 字节既可能被现有规则误解为其他编码，也可能在试解全部失败时回退到 ZIP 库的名称。编码样本验证中，CP949 的 `한글.png` 被现有规则按 GBK 解成 `茄臂.png`。CP949 与 GBK 的有效字节有重叠，调整自动优先级会引入新的歧义。 |
| N12 | 已修复并桌面验收 | 书籍详情的「检查页序」按 ZIP/CBZ 来源预览移动，确认后复核压缩包指纹和页记录，再在同一 SQLite 事务内重排该来源的 `page_index` 并按页面 ID 重映射阅读位置与书签。原 `rel_path` 与页面 ID 继续关联原图、译文、精修、擦除底图和打点。原图对应有缺失、重名或尺寸冲突时停止修正。编码候选产生不同页序时由用户选择预览。旧数据库缺少导入时的原包指纹，因此首次扫描只提供候选。见 [§6.6](#66-n12-旧压缩包页序验收)。 |
| N13 | 保持（已结案） | `find_archive_entry` 先用 `by_name` 查。旧导入保存的是 ZIP 库返回的名称，通常直接命中。新导入保存的重解码名称若与 ZIP 库的名称不同，直查失败后才逐条解码，匹配后立即返回，未命中时可能遍历全部条目。实际耗时尚无测量数据，条目索引暂不落库。 |
| N17 | 保持（已结案） | 沿用 `AGENTS.md` §1 的 `thumb` 路由和 `Cache-Control: public, max-age=3600`。磁盘缩略图重新生成后，同一 URL 的 WebView 缓存仍可能沿用至过期。 |
| N19 | 已修复并桌面验收 | 整卷 ZIP / PDF 复用 Rust 的 `pick_export_target`。`begin_export_session` 核销一次性令牌后使用用户选定的目标，输出路径留在 Rust 侧，完成提示显示文件名。整卷沿用选定时的目标快照和原件保护校验。原生对话框结果见 [§6.5](#65-n19--n21-原生保存对话框验收)。 |
| N20 | 保持（已结案） | 导入继续接收前端传入的来源路径。后端对源文件建立只读引用，源文件保持原样。 |
| N21 | 已修复并桌面验收 | 单页 PNG 和校对 JSON / LabelPlus TXT 在保存对话框确认时记录目标的存在状态、文件身份、长度和修改时间。一次性令牌携带该快照，期限仍为 10 分钟。应用在写暂存文件前及最终替换前复核，发现目标变更时拒绝覆盖。最终复核与原件保护共用提交锁。原生对话框结果见 [§6.5](#65-n19--n21-原生保存对话框验收)。 |
| N29 | 已按确认落地 | 辅助指标保留，`passed` 口径未改。若以后要改成「用 `mean_iou_matched` 判定」，需要重新标定 15–20 页的通过线，属另一轮 |
| N31 | 已完成并验证 | 方案改为采集真实入模张量；GPU 复跑 13 页全部低于 `2e-3`，见 §6.2 |
| N32 | 保持（已结案） | 测试日志目录由 `TEST_LOG_DIR` 按线程隔离。保留 `LOG_TEST_LOCK`，见第 2 节第 4 组。 |
| N36 | 已按确认落地 | `bundle.targets` 改为 `["nsis","msi"]`。全量打包产物类型与 `"all"` 在 Windows 上相同 |

### 5.2 环境限制，需人工确认

| 编号 | 情况 |
|---|---|
| N43 | jsdom 无 `<dialog>` 实现，模态性 / 焦点陷阱 / 置顶显示只能人工看（沿用 V27、V53） |

### 5.3 本轮改动了范围外文件（说明原因）

| 文件 | 原因 |
|---|---|
| `src-tauri/src/tests_audit_round3.rs`、`tests_inpaint_quality.rs`、`tests_phase1_2_audit.rs`、`tests_phase2_fixes.rs` | N2 的落盘前校验让 4 个用虚构页 id 直接调擦除的既有测试失败。为保持断言不变，只在其夹具里补了真实 book/page 记录（各 3–6 行）。这是修复成立所必需的最小改动 |
| `tools/web-tests/hooks/useRegionEdits.test.tsx`、`tools/web-tests/ui/regionStyleFields.test.tsx` | N42 扩大 typecheck 范围后暴露的 3 个真实类型错误（`expect` 第二参数误用）。只改断言的调用形式，断言内容与行为不变 |
| `package.json` | N42 的 `typecheck` 脚本追加第二步。`build` 脚本未改（仍是 `tsc --noEmit && vite build`） |
| `src-tauri/src/commands/pipeline.rs` | N38 把 `snapshot_registry` 搬出该文件（298 行放不下），保留 `pub(crate) use` 转出 |

## 6. 新发现

1. **N7 的丢弃点实际是 4 处，不是旧日志说的 3 处**。旧日志另有一处 216 行「翻译失败状态」的 `let _ = spawn_blocking(...).await`，与 265 行闭包内丢弃同类。已在修复中一并覆盖。
2. **`expect(actual).toBe(expected, msg)` 在 vitest 里是类型错误**（第二参数应传给 `expect`，不是 `toBe`）。N42 扩大范围后查出 3 处，这类错误在 vitest 运行时会被静默忽略（消息不显示），只在类型检查里能发现——说明 N42 的检查范围确实有必要。
3. **`%TEMP%` 的实际残留比日志记录的少，且大目录全是本项目的**。第二轮口径是 `nmv2-*` 22435 个 / 13.6 GB，2026-12-11 按授权清理时实测 `nmv2-*` 已是 **0 个**（此前已被清过），只剩 3 个 `nmv2_fix_log_fix-g3-corrupt_*`（各含一份 119 字节的 `db/writer_panic` 测试日志），已删除。清理后 `%TEMP%` 下 `nmv2-` / `nmv2_` 前缀为 0。
   剩余 `nm-*` 目录 2989 个、约 43.7 GB。**逐个核查后确认其中 41.9 GB 是本项目的副本，不是其他项目**：`nm-release-smoke-*`（18.1 GB，含 `src/` 完整源码、`bin/new-manga-v2.exe` + `portable.flag`、`cpu-target`/`cuda-target`、`full-golden` 对拍数据）、`nm-review-*`（13.6 GB，含 `AGENTS.md`/`DB_SCHEMA.md`/`src-tauri`/`target`）、`nm-recheck-*`（10.9 GB，同上）。此前把它们当成「其他会话的构建缓存」的判断是错的，已在报告中更正。
   按「只清编译缓存」处置，删除 10 项（两个 `target`/`cpu-target`+`cuda-target`、三个 `node_modules`、三个 `npm-cache`/`npmcache`），全部成功，C 盘可用空间 404.58 → 442.35 GB（**释放 37.77 GB**）。三个副本 41.9 → 2.02 GB，源码、便携 exe、黄金集对拍数据、修复前备份均保留。
   另有 2581 个 `nm-d4-*` / `nm-tile-*` 空目录（每个只含一个空 `allowed` 子目录，合计 0 字节），项目代码里搜不到创建这些名字的位置，未删。
4. **`media/pdf_budget.rs` 与 `pdf_geometry.rs` 都贴着 300 行上限**（改后 124 / 300 行）。后续若还要加 PDF 闸门，建议先拆分 `pdf_geometry.rs` 的矩阵运算部分。
5. RF-DETR 采集链路由 CPU 替身测试覆盖，真实权重在不同设备上的数值变化见下方 GPU 对拍。

### 6.1 N31 主力 RF-DETR GPU 检测对拍

2026-12-11 在 RTX 5070 Ti 上重跑 V56 的 16 张黄金页，每张原图的 SHA-256 与 V56 记录一致。PyTorch 使用 `rfdetr 1.7.0`、`torch 2.11.0+cu128` 和同一份 `model.safetensors`，两种预处理共用同一个 CUDA 模型，TF32 关闭。改动前加载器来自 `HEAD 4364f5d`，用模型的前置钩子采集真正入模的张量。改动后使用工作区的 `capture_input`。Rust 使用重编译的 `--release --features cuda` 导出器和 `rfdetr-seg-2xl` ONNX 权重，运行日志未出现 CPU 回退。

- **框数**。改动前后及 Rust 三路的逐页框数在 16 页全部相同，各为 159 框。PyTorch 两轮按同类别最大 IoU 一对一配对，159 框全部配对，最小配对 IoU 为 `0.99177`。
- **置信度**。159 对置信度绝对差的中位数为 `9.63e-5`，P95 为 `3.32e-3`，最大差为 `0.02003`，出现在 `kr_strip_02`（`0.60313 → 0.62316`）。
- **耗时**。PyTorch 预热后交替执行改动前后检测，每页各测 3 次，表中取中位数。计时包含预处理、GPU 推理和检测后处理。16 页中位耗时之和由 `3060 ms` 增至 `3380 ms`（`+320 ms`，`+10.5%`），逐页中位数的中位数由 `124.5 ms` 增至 `137.0 ms`。
- **实际入模张量**。13 张整页逐元素与 Rust 对照，最大绝对差由 `1.7136e-4` 升至 `3.3807e-4`，两次峰值均在 `manga_bw_05`，两种实现都为 `13/13` 低于 `2e-3`。改动前后 PyTorch 张量直接比较的最大差为 `2.0969e-4`。3 张长图走切片推理，纳入框数、置信度和耗时统计，未做整页张量比对。

| 黄金页 | 框数（前 → 后） | 耗时中位数 ms（前 → 后） | 最大置信度差 | 入模张量对 Rust 最大差（前 → 后） |
|---|---:|---:|---:|---:|
| `kr_color_01` | 8 → 8 | 126 → 140 | `8.92e-4` | `1.13e-4 → 1.89e-4` |
| `kr_color_02` | 7 → 7 | 125 → 137 | `2.92e-5` | `1.10e-4 → 1.86e-4` |
| `kr_color_03` | 10 → 10 | 126 → 139 | `5.87e-5` | `1.63e-4 → 3.04e-4` |
| `kr_strip_01` | 20 → 20 | 482 → 528 | `1.75e-3` | — |
| `kr_strip_02` | 20 → 20 | 482 → 536 | `2.00e-2` | — |
| `kr_strip_03` | 25 → 25 | 482 → 536 | `3.26e-3` | — |
| `manga_bw_01` | 7 → 7 | 123 → 136 | `3.96e-3` | `1.57e-4 → 3.05e-4` |
| `manga_bw_02` | 10 → 10 | 125 → 135 | `4.38e-3` | `1.58e-4 → 3.02e-4` |
| `manga_bw_03` | 2 → 2 | 123 → 135 | `1.11e-5` | `1.59e-4 → 2.63e-4` |
| `manga_bw_04` | 12 → 12 | 125 → 138 | `1.90e-2` | `1.52e-4 → 2.79e-4` |
| `manga_bw_05` | 8 → 8 | 124 → 136 | `1.31e-3` | `1.71e-4 → 3.38e-4` |
| `manga_furigana_01` | 4 → 4 | 124 → 137 | `6.68e-4` | `1.64e-4 → 3.19e-4` |
| `manga_furigana_02` | 6 → 6 | 123 → 136 | `2.89e-4` | `1.63e-4 → 3.00e-4` |
| `manga_furigana_03` | 9 → 9 | 124 → 136 | `1.29e-4` | `1.49e-4 → 3.10e-4` |
| `manga_sfx_01` | 3 → 3 | 123 → 137 | `9.41e-4` | `1.63e-4 → 2.77e-4` |
| `manga_sfx_02` | 8 → 8 | 123 → 138 | `1.07e-4` | `1.71e-4 → 3.17e-4` |

本次覆盖检测和预处理。逐页 JSON、每轮耗时、采集张量、运行日志和对照脚本保存在本地 `target` 目录。[对拍汇总 JSON](../../src-tauri/target/n31-rfdetr-20261211-1796950531659/comparison.json)

### 6.2 N31 恢复 GPU 预处理后的复跑

2026-12-11 将 PyTorch RF-DETR 的像素缩放、双线性抗锯齿缩放和 ImageNet 归一化恢复到 CUDA，保留 `capture_input`。采集的是传给模型的同一个归一化张量，推理计时结束后再复制回 CPU 写出。沿用 §6.1 的 RTX 5070 Ti、权重、16 张 V56 黄金页及计时方式。已核验原图 SHA-256。使用原 GPU 加载器 `4364f5d` 同轮复跑基线，并重新生成 Rust CUDA 参考结果。

- **框数和置信度**。16 页逐页一致，原基线、恢复版和 Rust 各检出 159 框。恢复版的框坐标、类别和置信度与本轮和上轮的原 GPU 基线完全一致，置信度最大绝对差为 `0`。
- **耗时**。预热后交替运行两种加载器，每页各跑 3 次。逐页中位耗时之和为原基线 `3095 ms`、恢复版 `3087 ms`，只差 `8 ms`（`−0.26%`），两者的单页中位耗时均为 `126 ms`。上一轮的原 GPU 基线为 `3060 ms`，CPU 预处理试验版为 `3380 ms`。
- **入模张量**。13 张整页的恢复版张量与同轮原 GPU 基线逐位相同。与 Rust CUDA 的最大绝对差为 `1.7136335e-4`（`manga_bw_05`），`13/13` 低于 `2e-3`。3 张长图仍计入检测统计，整页张量仅对未切片页比较。

| 黄金页 | 框数 | 耗时中位数 ms（原 GPU → 恢复版） | 恢复版入模张量与 Rust 最大差 |
|---|---:|---:|---:|
| `kr_color_01` | 8 | 126 → 127 | `1.13e-4` |
| `kr_color_02` | 7 | 127 → 126 | `1.10e-4` |
| `kr_color_03` | 10 | 130 → 128 | `1.63e-4` |
| `kr_strip_01` | 20 | 488 → 490 | — |
| `kr_strip_02` | 20 | 490 → 481 | — |
| `kr_strip_03` | 25 | 484 → 487 | — |
| `manga_bw_01` | 7 | 125 → 124 | `1.57e-4` |
| `manga_bw_02` | 10 | 124 → 126 | `1.58e-4` |
| `manga_bw_03` | 2 | 124 → 124 | `1.59e-4` |
| `manga_bw_04` | 12 | 127 → 126 | `1.52e-4` |
| `manga_bw_05` | 8 | 125 → 127 | `1.71e-4` |
| `manga_furigana_01` | 4 | 126 → 124 | `1.64e-4` |
| `manga_furigana_02` | 6 | 125 → 124 | `1.63e-4` |
| `manga_furigana_03` | 9 | 127 → 126 | `1.49e-4` |
| `manga_sfx_01` | 3 | 124 → 124 | `1.63e-4` |
| `manga_sfx_02` | 8 | 123 → 123 | `1.71e-4` |

本轮逐页数据和逐位一致性检查保存在新的本地目录，§6.1 的原始产物也保留。[对拍汇总 JSON](../../src-tauri/target/n31-gpu-restored-20261211-1796951784100/comparison.json) · [一致性验证 JSON](../../src-tauri/target/n31-gpu-restored-20261211-1796951784100/verification.json)

### 6.3 W1–W6 首轮桌面验收

2026-12-11 使用当前工作区构建独立 Windows CUDA 测试版，窗口标题为 `New Manga v2 W1-W6 QA`。应用使用独立便携 SQLite、三张自绘测试页和单独的 WebView 标识。W2、W4、W6 用测试库的短时写锁复现真实保存等待，屏幕操作和持久化结果分开核对。没有使用日常书库。验收前后测试源图的 SHA-256 均一致。

| 编号 | 结论 | 桌面观察与持久化核对 |
|---|---|---|
| W1 / N2 | 首轮停在确认框，续验见 §6.4 | 本地回环擦除插件已收到 `qa-race` 的图像和掩膜，请求暂停返回。桌面已打开「W1 专用测试章节」的删除确认框。Rust 回归复跑通过，覆盖先写缓存后删章和先删页后拒绝落盘两种顺序。 |
| W2 / N22 | 通过 | 编辑第 1 页气泡 #1 后，在 SQLite 写入仍等待时按 `Alt+↓`。界面当时仍停在 #1，写入结束后自动定位并选中 #2。`Ctrl+R` 后 #1 仍显示 `W2 saved before next bubble`。译文框内的普通 Tab 仍用于移动焦点。 |
| W3 / N23 | 通过 | 「文字设置」字号初值 `31`，自动字号关闭。清空输入框并点击标题导致失焦，输入框恢复 `31`，刷新后仍是 `31`，SQLite 的 `typeset.default_font_size` 也为 `31`。 |
| W4 / N25 | 通过 | 第 1 页输入 `N25 QA 5x Enter`，按 Enter 共 5 次，覆盖一次待写入和写入完成后的重复按键。问题列表刷新后仍为 1，SQLite 仅有这条备注。另在微软拼音候选窗打开时按 Enter，再用空格选择「你」，两次组合操作都没有新增打点。 |
| W5 / N14 | 通过 | 第 2 页三个气泡使用同样的 `WMWM 0123` 和字号 `75`。旧文件名 stem `impact` 与当前族名 `Impact` 在 Windows WebView 上呈现相同的粗窄字形，第三个使用默认字体的气泡显著不同。旧行的 `font_family` 保持 `impact`。 |
| W6 / N27 | 快速操作未通过，分步操作持久化通过 | 常速修改后紧接着点「竖排」，保存期间「居中」已禁用，最终 SQLite 保存新译文和 `vertical`，对齐仍为 `start`。人为延长保存时，实际点击停用中的「居中」也未被执行，第二轮只保存了新译文，布局仍为 `horizontal/start`。等空闲后分别点「竖排」「居中」，`Ctrl+R` 并重开工作台，气泡 #2 仍显示 `N27 final desktop QA`、竖排、居中。SQLite 为 `vertical/center`。两轮均未发生旧译文覆盖。 |

W6 的桌面入口把保存活动纳入 `blocked`，精修面板据此禁用排版按钮，保存队列没有收到被禁用的点击。现有组件回归覆盖了进入队列后的字段合并。桌面验收确认了保存期间的控件状态差异。

验收保留于本地 `target` 独立目录。[刷新后 SQLite 快照](../../src-tauri/target/desktop-w1-w6-1796952325396/W2-W6-after-refresh.json) · [W6 首次快速操作](../../src-tauri/target/desktop-w1-w6-1796952325396/W6-fast-first.json) · [W6 保存中重试](../../src-tauri/target/desktop-w1-w6-1796952325396/W6-during-save.json) · [W4 五次 Enter 后快照](../../src-tauri/target/desktop-w1-w6-1796952325396/W4-after-five.json) · [W1 回环事件](../../src-tauri/target/desktop-w1-w6-1796952325396/w1-events.jsonl)

### 6.4 W1–W6 修复和桌面复验

N27 继续沿用同一气泡保存队列。纯气泡保存期间保留排版方向与对齐按钮，点击按顺序合并到待写气泡。整页锁定、结构编辑等活动仍按原有规则拦截。首次复跑时发现同步的 `update_region` 在等 SQLite 写锁时也会阻塞桌面输入，已将该命令改用异步入口和阻塞线程池，后台写入全程持有原全局并发锁。组件回归会模拟真实保存状态，覆盖两个排版按钮仍可用以及结构保存期间按钮禁用。

| 编号 | 复验结果 |
|---|---|
| W1 / N2 | 回环擦除请求还未返回时，在桌面上确认删除独立的「W1 专用测试章节」。应用提示「当前正在执行『单框重擦』，请等待完成后再删除章节」，SQLite 保留该页。放行回环响应后，`cache/clean/qa-book/qa-race.png` 出现且 `inpaint_status=done`。再次通过桌面删除该测试章，章、页、气泡与底图均消失，其余两页和打点保留。三张合成源图 SHA-256 与验收前一致，SQLite 外键检查通过。两种底图落盘顺序由 Rust 回归覆盖。 |
| W2 / N22 | 异步写入版用 SQLite 短时写锁延长保存。在 #1 尚未落库时按 `Alt+↓`，保存后跳到 #2。`Ctrl+R` 后 #1 的译文 `W2 final saved then moved` 仍在。 |
| W3 / N23 | 复验时清空字号 `31` 并失焦，界面恢复 `31`。后续 SQLite 快照仍为 `31`。 |
| W4 / N25 | 对待保存备注按 Enter 五次，覆盖保存等待和结束后的重复按键。列表和 SQLite 只出现 `N25 recheck five Enter` 一条。微软拼音候选窗打开时按 Enter 未新增打点。 |
| W5 / N14 | 第 2 页重新观察到旧 `impact` 和当前 `Impact` 的字形一致，默认字体对照明显不同。 |
| W6 / N27 | 最终版在 #2 初始为 `horizontal/start` 时改译文，连续点击「竖排」「居中」。两次点击后的只读快照仍是旧译文和 `horizontal/start`，确认点击发生在首次保存落库前。写锁释放后，SQLite 同时保存 `N27 final queued and persisted`、`vertical`、`center`。`Ctrl+R` 后重开工作台，核对译文及两个高亮排版选项，三项均保留，期间未补点。 |

两批数据均为独立便携库，验收数据和源图均保留。[W1 在途拒绝](../../src-tauri/target/desktop-w1-w6-recheck-1796953456161/W1-inflight-delete-blocked.json) · [W1 擦除完成、删除前](../../src-tauri/target/desktop-w1-w6-recheck-1796953456161/W1-after-inpaint-before-delete.json) · [W1 删除后](../../src-tauri/target/desktop-w1-w6-recheck-1796953456161/W1-after-delete.json) · [W6 两次点击后、落库前](../../src-tauri/target/desktop-w1-w6-final-1796953729177/W6-final-while-locked.json) · [W6 刷新后](../../src-tauri/target/desktop-w1-w6-final-1796953729177/W6-final-after-reload.json)

### 6.5 N19 / N21 原生保存对话框验收

2026-12-11 使用当前 Windows CPU 测试构建和独立便携库，测试书为包含两页合成图与译文的文件夹来源 `N19-N21 QA`。从书籍详情和工作台打开 Windows 原生保存对话框。目标变更用例仅在测试构建的 WebView 中暂停，暂停点位于原生对话框确认并由 Rust 签发令牌之后、前端提交导出之前。另一个进程在此时新建、改写或替换目标，再从界面恢复真实导出。

| 入口 | 正常保存 | 原生对话框取消 | 选定后目标变更 |
|---|---|---|---|
| N19 整卷 ZIP | 原生确认覆盖既有测试文件，成品含两张可解码 WebP，ZIP CRC 校验通过 | 未创建 `cancel-book.zip` | 新建目标后拒绝覆盖，外部写入保留 |
| N19 整卷 PDF | 成品共两页，两页均可提取对应的测试译文 | 未创建 `cancel-book.pdf` | 原生确认覆盖后，原地改写目标，应用拒绝覆盖并保留改写内容 |
| N21 单页 PNG | 第 1 页成品为 `660 × 850` PNG，已叠加译文 | 未创建 `cancel-page.png` | 新建目标后拒绝覆盖，外部写入保留 |
| N21 校对 JSON | `new-manga-text-v1` 包含两页的原有译文 | 未创建 `cancel-proof.json` | 原生确认覆盖后，换成同长度、同修改时间的另一文件，应用仍拒绝覆盖并保留替换文件 |
| N21 LabelPlus TXT | 两页译文均可按顺序读回 | 未创建 `cancel-proof.txt` | 新建目标后拒绝覆盖，外部写入保留 |

首次验收发现 Windows 原件校验无法打开文件夹来源的目录句柄，导致既有目标在快照核对前被拒绝。`file_identity` 加上 `FILE_FLAG_BACKUP_SEMANTICS` 后可读取目录身份。`test_phase4_zip_export_and_cancel_cleanup` 增加文件夹来源覆盖既有非原件目标的回归。修复后重跑上表 15 个用例，5 个外部变更目标的 SHA-256 在导出尝试后均与外部写入值一致，两个合成源图的 SHA-256 保持一致。SQLite 完整性和外键检查通过，导出目录与会话暂存目录均无临时成品残留。[本地验收结果及哈希](../../src-tauri/target/native-save-n19-n21-026cfc0/desktop-results.json)

`cargo check`、`cargo check --features cuda --all-targets`、`npm run typecheck` 均通过。`cargo test --lib` 为 233 通过、0 失败、2 忽略。

#### CUDA 免安装便携版后台复验

2026-12-11 使用 main 提交 `4d42971` 生成的 CUDA x64 免安装便携版。测试副本的 `new-manga-v2.exe` 与发布目录中的程序 SHA-256 一致。使用独立便携库，测试书 `N19-N21 QA` 包含两页合成图和译文 `Audit text 1`、`Audit text 2`。

在当前 Windows 登录会话内创建独立的 Win32 桌面，在该桌面运行测试副本和 WinApp CLI 0.8.0。用 `winapp ui list-windows` 按测试进程 PID 找到所属原生对话框，再按窗口句柄定位 `FileNameControlHost` 下的「文件名」输入框。用 `set-value` 填入测试路径，用 `get-value` 确认读回一致，再用 `invoke` 触发「保存」「取消」或覆盖确认。所有原生对话框均在后台操作，前台键鼠保持可用。PDF 格式通过 WebView2 选择，导出状态通过 WebView2 读取。

| 入口 | 正常保存 | 中文原生对话框取消 | 选定后目标变更 |
|---|---|---|---|
| N19 整卷 PDF | `saved-book.pdf` 共两页，两页均可提取对应译文 | 未创建 `cancel-book.pdf` | 原生确认覆盖后原地改写 `changed-book.pdf`，应用拒绝覆盖 |
| N21 单页 PNG | `saved-page.png` 为 `660 × 850` PNG，已叠加译文 | 未创建 `cancel-page.png` | 选定后新建 `changed-page.png`，应用拒绝覆盖 |
| N21 校对 JSON | `saved-proof.json` 格式为 `new-manga-text-v1`，两页译文均正确 | 未创建 `cancel-proof.json` | 原生确认覆盖后，用长度和修改时间相同、文件身份不同的文件替换 `changed-proof.json`，应用拒绝覆盖 |
| N21 LabelPlus TXT | `saved-proof.txt` 中两页译文顺序正确 | 未创建 `cancel-proof.txt` | 选定后新建 `changed-proof.txt`，应用拒绝覆盖 |

目标变更的复现步骤如下。

1. **整卷 PDF 和单页 PNG。** 在测试库中将首张合成页的 `clean_image_path` 设为 `NULL`，触发缺少擦除底图的确认。PDF 选中预先创建的测试目标，在原生对话框确认覆盖。PNG 选中尚不存在的测试路径。原生对话框关闭后，应用会等待用户确认使用原图。在此期间，从另一个进程原地改写 PDF 目标或新建 PNG 目标。随后用 `winapp ui invoke` 触发「使用原图继续」或「使用原图导出」。
2. **校对 JSON 和 LabelPlus TXT。** 在测试副本的 WebView2 调试会话中，通过 `Debugger.setBreakpointOnFunctionCall` 对 `window.__TAURI_INTERNALS__.invoke` 设置函数调用断点，条件为 `arguments[0] === 'write_exported_text_file'`。JSON 选中预先创建的测试目标并在原生对话框确认覆盖，TXT 选中尚不存在的测试路径。断点命中时，保存对话框已关闭、Rust 已签发令牌，写入命令尚未提交。在外部进程中替换 JSON 目标并保留原长度和修改时间，或新建 TXT 目标，再移除断点并恢复执行。
3. **核对结果。** 每次外部变更后记录目标文件的 SHA-256，再在应用显示「导出目标在选择后发生变化，已拒绝覆盖」后复核。四个用例的哈希均与外部写入后的值一致。测试源图的 SHA-256 保持一致，SQLite 完整性和外键检查通过。测试进程和临时 WebView2 调试端口均已关闭。

12 项均通过。[后台验收记录及文件哈希](../../src-tauri/target/portable-qa-4d42971/background-ui-release/acceptance.json)

### 6.6 N12 旧压缩包页序验收

2026-12-11 在独立 Windows 便携测试库中载入两页合成旧 CBZ。书籍详情的预览显示 `あ.png` 从第 2 页移至第 1 页，`え.png` 从第 1 页移至第 2 页，两张原图均可预览。确认后再次检查显示「顺序一致」。SQLite 读回确认原页 ID、原读图键、译文、精修锁和问题打点均留在原图上，阅读位置与书签随 `page-e` 移至第 2 页。源 CBZ SHA-256、SQLite 完整性及外键检查通过。[本地桌面验收证据](../../src-tauri/target/n12-native-smoke/desktop-results.json)

`g18_archive_order` 覆盖跨章节保序、擦除底图保留、条漫进度、已按新规则导入的书、来源包变更及重名条目。Web 回归覆盖人工核对时的选项确认，以及等待阅读进度保存后提交。CPU 和 CUDA 编译检查、前端类型检查、Web 测试均通过，Rust 单测 236 通过、2 忽略。

## 7. 独立全量审核后续处置

### F-01 迁移库生成的自建备份无法恢复

**已修复。** 基线为 `da1855d` 的独立审核发现，从旧库迁移时 SQLite 重建并重命名 `books` 和 `pages`，把表定义的开头保存为 `CREATE TABLE "books" (` 和 `CREATE TABLE "pages" (`。恢复校验逐字比较结构，因此会拒绝应用用迁移库自行生成的备份。

恢复校验仅对这两张表的建表语句开头统一表名引号。表定义正文、索引和其他对象仍逐字核对，完整性、外键和恢复前的数据校验继续执行。[结构比较](../../src-tauri/src/db/restore_validation.rs)

回归夹具使用 `v0.1.0` 发布标签（`3a8377d5251dc6712f254eec5d00987083de647f`）的原始 SQLite DDL。测试通过 `DbManager::open` 执行实际迁移，再走应用的备份和恢复入口。修复前复现了正常备份被拒，修复后确认书名、页面 ID 和已备份译文正确恢复。额外触发器、额外视图和 `books` 新增列分别被结构校验拒绝，拒绝后测试库中的当前书名和译文仍保留。[夹具](../../src-tauri/src/db/test_fixtures/v0.1.0-schema.sql) · [4 项恢复回归](../../src-tauri/src/db/restore_schema_tests.rs)

`cargo test --locked --lib` 共 240 项通过、2 项忽略。默认与 CUDA 编译检查、`npm run typecheck` 和 `npm run test:web` 均通过，Web 测试为 Node 74 项、Vitest 55 项。

### F-02 章节变更后保留阅读位置与书签

**已修复。** 重排或删除章节时，在同一 SQLite 事务内读取变更前后的可见页顺序，按页面 ID 重映射阅读位置和书签。当前页随章节被删时优先跳到原顺序中下一张仍存在的页，没有下一张则回到上一张，全书无页时回到第 1 页的初始位置。被删页的书签随之清理。条漫页序或页号变化时重置纵向像素偏移。旧条漫记录遇到不能安全对应的页号空洞时回滚本次章节操作，并提示切到单页模式确认位置后重试。

书籍详情中的章节重排和删除先等待该书已排队的阅读状态保存。N12 和章节操作共用按页面 ID 映射的代码，压缩包修正仍按预览校验规则处理。[事务入口](../../src-tauri/src/db/repo_chapters.rs) · [阅读状态映射](../../src-tauri/src/db/repo_reading_order.rs)

### F-03 批量移除按书籍报告结果

**已修复。** 批量移除继续使用单本移除的保护和清理逻辑，一本失败后继续处理剩余书籍。后端返回成功移除的书籍 ID 与逐本失败原因。书架刷新列表、显示成功与失败数量，并保留可以查看的失败明细。[批量结果](../../src-tauri/src/db/repo_books_meta.rs) · [书架处理](../../src/components/bookshelf/useBatchBookRemoval.ts)

F-02 和 F-03 新增 5 项 Rust 回归和 3 项 Web 界面回归。覆盖章节重排、删去前面的章节、当前页被删时选择邻页、旧条漫歧义事务回滚，以及批量移除遇到失效 ID 后继续执行并保留原图。界面用例覆盖等待阅读保存和部分失败后的刷新与明细。默认及 CUDA 编译检查、前端类型检查均通过。Rust 全量 245 项通过、2 项忽略，Web 全量 Node 74 项、Vitest 58 项通过。[Rust 回归](../../src-tauri/src/tests_audit_fixes/g19_bookshelf_state.rs) · [Web 回归](../../tools/web-tests/ui/bookshelfState.test.tsx)

### 默认忽略的两项专项复验

2026-12-11 在 F-02、F-03 修复后的工作树上显式运行两项 Rust 专项测试。两项均通过。

- **PDF 真实阅读器检索。** 确认 `pymupdf 1.28.2` 和 `pypdfium2 5.15.2` 可导入。在 `src-tauri/` 运行 `cargo test --locked --lib pdf_search_reader_gate -- --ignored --nocapture`。MuPDF 和 PDFium 均通过 5 个合成 PDF 样本的文本验证，覆盖混合横排、竖排、旋转、长文本和文字越界。[检索断言](../../tools/check_pdf_search.py)
- **CUDA 真机模型推理。** RTX 5070 Ti、CUDA 13.5 和 cuDNN 9.29 环境可用。默认模型目录中，RF-DETR、RT-DETR、Hayai OCR v2.7 和 LaMa 的四份模型清单共列出六个文件，SHA-256 均与清单一致。给测试进程的 `PATH` 加上默认 CUDA 便携目录以加载运行库 DLL 后，在 `src-tauri/` 运行 `cargo test --locked --features cuda --lib test_real_gpu_models_smoke -- --ignored --nocapture`。ORT 与 Candle 的运行日志均未出现 CPU 回退。[真机测试](../../src-tauri/src/tests_phase2.rs)

| CUDA 模型 | 断言结果 | 测试计时（含模型加载） |
|---|---|---|
| RF-DETR | 检出 1 个框 | 3,654 ms |
| RT-DETR | 检出 1 个框 | 885 ms |
| Hayai OCR v2.7 | 单图返回 1 条识别结果 | 1,096 ms |
| LaMa | 擦除结果的输出像素数符合预期 | 391 ms |

## 8. v0.2.0 发布包验收

2026-12-11 至 2026-12-12 基于 main 提交 `dcc693b` 完成默认口径打包和「全部成果」口径打包，发布页为 [v0.2.0](https://github.com/peakwheat-pixel/wheat-manga/releases/tag/v0.2.0)。便携版和四个安装包均由该提交构建。

### 8.1 打包前核对

本地 `main` 与 `origin/main` 同为 `dcc693b`，工作区无改动。默认便携目录 `src-tauri/target/release-dist/New-Manga-v2_x64_cuda_portable/` 的 `data\library.sqlite` 完整性检查通过，共 1 本书 169 页，翻译状态为 157 页 `done`、12 页 `skipped`，擦除状态为 169 页 `done`，没有停在 `running` 的页面，`export-staging\` 为空，也没有运行中的实例。组装只覆盖程序文件，该目录的 `data\` 原样保留，打包后的程序与本次 `--features cuda` 构建产物的 SHA-256 一致。

### 8.2 产物与载荷核对

| 产物 | 大小（bytes） | 载荷核对 |
|---|---|---|
| `New-Manga-v2_0.2.0_x64_cuda_portable/` | 1,692,529,524 | `new-manga-v2.exe`、`portable.flag`、28 个运行库 DLL、`LICENSE` 与使用说明，不含 `data\` |
| `New-Manga-v2_0.2.0_x64_cuda_setup.exe` | 962,157,163 | 28 个运行库 DLL 齐全 |
| `New-Manga-v2_0.2.0_x64_cuda.msi` | 1,124,315,136 | 28 个运行库 DLL 齐全，另含 `DirectML.dll`、`onnxruntime_providers_tensorrt.dll`、`onnxruntime_providers_nv_tensorrt_rtx.dll` 与 `new_manga_v2_lib.dll` |
| `New-Manga-v2_0.2.0_x64_cpu_setup.exe` | 14,369,174 | 9 个 MSVC CRT DLL，无 CUDA、cuDNN 或 ORT CUDA Provider |
| `New-Manga-v2_0.2.0_x64_cpu.msi` | 38,617,088 | 9 个 MSVC CRT DLL、`DirectML.dll` 与 `new_manga_v2_lib.dll`，无 CUDA、cuDNN 或 ORT CUDA Provider |

用 7-Zip 列出两个 NSIS 安装包的文件清单，用 Windows Installer 的 `File` 表列出两个 MSI 的文件清单。28 个运行库由 MSVC CRT 9 个、ORT CUDA Provider 2 个、CUDA 13 运行时 7 个和 cuDNN 9 运行时 10 个组成。CPU 与 CUDA 两套 `tauri build --bundles nsis,msi` 均成功，`npm run typecheck` 通过。

```text
95c9d06a870da82e2287597bf1bca2480d7848a17e0c089f14549b65d5c3b346  New-Manga-v2_0.2.0_x64_cpu_setup.exe
9a7d05040908c6dd587aa0fc2c598bb927b1e649df012db87aa82afb273e0422  New-Manga-v2_0.2.0_x64_cpu.msi
8dd432f137134d9952ac64f5bfeff705aa7a0ccee393aa7aad141d12f2c626cd  New-Manga-v2_0.2.0_x64_cuda_setup.exe
8258406ec3c8e7e2b982f245ad8d0300dfab33dbbfe0cef8ef103be96c213260  New-Manga-v2_0.2.0_x64_cuda.msi
```

CUDA 便携版目录内 `new-manga-v2.exe` 的 SHA-256 为 `c61440a3f7d6d4e3283220ee458ecefb631f06c4004d49d7c194ccdb03855ff9`。

发布页的四个安装包和 `SHA256SUMS.txt` 先以草稿上传，再按 GitHub 记录的大小和 SHA-256 与本地文件逐个核对，五项均一致后才正式发布。

### 8.3 后台导出验收

对默认便携目录和 `v0.2.0` 版本化目录各执行一次 `npm run test:portable:exports`，每次 15 项均通过。两次测试副本的 `new-manga-v2.exe` 与发布目录中的程序 SHA-256 一致。每次都新建两页合成书 `N19-N21 QA` 和独立便携库，译文为 `Audit text 1`、`Audit text 2`。测试副本和 WinApp CLI 0.8.0 运行在独立的 Win32 桌面内，第一次为 `WheatQac95b1f34e948`，第二次为 `WheatQa388dd50789a1`。全部 30 个原生保存对话框均非前台窗口，前台键鼠保持可用。

| 入口 | 正常保存 | 中文原生对话框取消 | 选定后目标变更 |
|---|---|---|---|
| N19 整卷 ZIP | `saved-book.zip` 含 `0001.webp`、`0002.webp`，均为 `660 × 850`，覆盖已有目标前经原生确认 | 未创建 `cancel-book.zip` | 选定后新建 `changed-book.zip`，应用拒绝覆盖 |
| N19 整卷 PDF | `saved-book.pdf` 共两页，两页均可提取对应译文 | 未创建 `cancel-book.pdf` | 原生确认覆盖后原地改写 `changed-book.pdf`，应用拒绝覆盖 |
| N21 单页 PNG | `saved-page.png` 为 `660 × 850` PNG，已叠加译文 | 未创建 `cancel-page.png` | 选定后新建 `changed-page.png`，应用拒绝覆盖 |
| N21 校对 JSON | `saved-proof.json` 格式为 `new-manga-text-v1`，两页译文均正确 | 未创建 `cancel-proof.json` | 原生确认覆盖后替换 `changed-proof.json`，应用拒绝覆盖 |
| N21 LabelPlus TXT | `saved-proof.txt` 中两页译文顺序正确 | 未创建 `cancel-proof.txt` | 选定后新建 `changed-proof.txt`，应用拒绝覆盖 |

每次外部变更后，应用均显示「导出目标在选择后发生变化，已拒绝覆盖，请重新选择保存位置」，目标文件的 SHA-256 与外部写入后的值一致。两次验收中各格式的保存产物字节数相同，测试源图的 SHA-256 保持一致，SQLite 完整性和外键检查通过，验收期间发布包程序哈希未变化。验收后默认便携目录的 `data\library.sqlite` 仍是打包前的那一份，测试副本的程序文件已删除，没有残留进程。

[默认目录验收记录](../../src-tauri/target/portable-export-qa/run-6wb1beog/acceptance.json) · [版本化目录验收记录](../../src-tauri/target/portable-export-qa/run-spt4ve4q/acceptance.json) · [发布说明](../../src-tauri/target/release-dist/v0.2.0/RELEASE_NOTES_v0.2.0.md)

### 8.4 未执行项

本版没有对安装包做实际安装、静默部署和隔离环境启动测试，载荷结论只来自文件清单。`v0.1.0` 发布说明中的纯净 `PATH` 沙盒验收和真机 GPU 全链路冒烟结果没有在 `v0.2.0` 上重跑。便携版目录没有作为发布页资产上传。

### 8.5 打包顺序与过程记录

CPU 构建的 `beforeBuildCommand` 会清理 `target\release\` 中的 CUDA 和 ORT Provider DLL，并把 `gen\win-crt\` 重建为仅 MSVC CRT，因此全量口径先出 CUDA 便携版和 CUDA 安装包，最后出 CPU 安装包。CPU 构建之后执行 `node tools/build_portable.mjs --versioned --skip-build --dry-run` 会被运行库校验拦下，提示缺少 `onnxruntime_providers_cuda.dll`。

本次为避免 WiX 误打包旧载荷，在构建 CUDA 安装包前清空了 `src-tauri\target\release\bundle\`，其中 `v0.1.0` 的两个本地安装包副本随之删除。`v0.1.0` 发布页上的资产未受影响。

## 9. 章节布局、散图导出和翻译选项

2026-12-12 在 CUDA 便携预览版上完成后台验收。预览程序的 SHA-256 为 `3ff2ffb8d6c8d82cd979912e2777d53b810dcae1cd947c9917c1e0be80519c71`。验收使用 WinApp CLI 0.8.0、独立 Win32 桌面、独立便携测试库和两页合成书。文件夹选择框和原有的保存框均未进入前台，测试结束后关闭测试进程及 WebView2 调试端口。

| 改动 | 后台验收结果 |
|---|---|
| 章节列表布局 | 用长章节标题验证，来源类型、页数和完成进度保持单行，UI 实测三个元素均为 `white-space: nowrap`。 |
| 整卷独立图片 | 在中文原生目录选择框中选择父目录，应用新建「图片 - 书名」子目录。PNG、JPEG 和 WebP 各保存两张 `660 × 850` 图片，文件名依次为 `0001`、`0002`，解码结果与所选格式匹配。目录选择取消后无产物。目录已选定、页面仍在等待「使用原图继续」确认时，由测试进程在目标位置新建同名目录并写入标记文件。继续导出后应用拒绝覆盖，标记文件的 SHA-256 保持一致，无残留暂存目录。 |
| 成人题材模板 | 工作台可以显式从默认「日漫自然口语」切换到「成人题材（18+）」。模板要求翻译可处理的气泡，并标记需要人工校对的片段。测试覆盖模板注册与选择，云端服务商的内容限制仍按服务商规则执行。 |
| 翻译质量 | 工作台默认显示「普通翻译」。切换到「高质量翻译」再切回，分别在测试库中读到 `translation.high_quality` 为 `true` 和 `false`。高质量模式向同一供应商增加一轮校对请求，未返回有效校对的气泡保留初稿。 |

同一预览程序通过 N19、N21 原有 15 项回归。整卷 ZIP、整卷 PDF、单页 PNG、校对 JSON 和 LabelPlus TXT 分别验证了保存、取消、选定后目标变更时拒绝覆盖。测试源图哈希保持一致，测试库完整性检查通过。

新增三项 Rust 回归，覆盖独立图片页序、取消清理及同名目录保留，旧备份缺少新模板时的兼容性及内置模板校验，以及普通与高质量模式的请求次数、部分校对与无效响应回退。`cargo check --locked` 和 `npm run typecheck` 通过，Rust 执行 248 项通过、2 项按默认配置忽略，前端 Node 74 项及 Vitest 58 项均通过。[散图回归](../../src-tauri/src/export/image_directory.rs) · [备份回归](../../src-tauri/src/db/backup_limit_tests.rs) · [翻译回归](../../src-tauri/src/tests_audit_fixes/g4_pipeline.rs)

本机验收产物见 [新增功能验收记录](../../src-tauri/target/portable-release-qa-dcc693b/feedback-ur1nboqd/feedback-acceptance.json) 和 [N19、N21 回归记录](../../src-tauri/target/portable-export-qa/run-1l22l_0l/acceptance.json)。

### 9.1 最终 CUDA 便携包复验

2026-12-12 从 `main` 提交 `0b2e0819910ca37a8f12362101ffb5245df21384` 执行 `npm run build:portable`，产物为 `src-tauri/target/release-dist/New-Manga-v2_x64_cuda_portable/`，含 28 个运行库 DLL。交付目录中的 `new-manga-v2.exe` 与 CUDA release 构建产物及两次后台验收副本的 SHA-256 一致。

```text
a4684eaa5429c8a274308078b2131ee0be29273db002f9b0819eda914c4d9392  new-manga-v2.exe
```

**原 `data` 目录保留。** 打包前采集目录清单，在组装完成和后台复验结束后分别重核。包含 `library.sqlite` 在内的 230 个文件 SHA-256 一致，1 个链接指向的目标一致，包含 `data` 根目录在内的 10 个目录文件系统身份一致。两轮复验使用程序副本及各自独立的便携测试库，在独立 Win32 桌面通过 WinApp CLI 0.8.0 运行。5 个原生目录选择框和 15 个原生保存框均未进入前台，测试程序和 WebView2 调试端口均已清理。[打包及数据核对记录](../../src-tauri/target/portable-release-qa-0b2e081/package-verification.json)

| 功能 | 最终包复验结果 |
|---|---|
| 章节列表布局 | 长标题测试中，来源类型、页数与完成进度均保持单行，实际计算样式均为 `white-space: nowrap`。 |
| 整卷独立图片 | PNG、JPEG、WebP 各成功导出两张 `660 × 850` 图片，文件名按页码排序，解码格式正确。取消未生成产物。选定父目录后，在「使用原图继续」确认前新建同名目标目录并写入标记文件，应用拒绝覆盖，标记文件哈希一致，暂存目录已清理。 |
| 成人题材模板 | 工作台默认使用「日漫自然口语」，可切换到「成人题材（18+）」。 |
| 翻译质量 | 「普通翻译 → 高质量翻译 → 普通翻译」切换成功，测试库分别保存 `translation.high_quality = true` 和 `false`。 |

两页合成源图哈希一致，四项复验均通过。[最终包功能验收记录](../../src-tauri/target/portable-release-qa-dcc693b/feedback-67hasute/feedback-acceptance.json)

| N19、N21 导出入口 | 保存 | 取消 | 选定后目标变更 |
|---|---|---|---|
| 整卷 ZIP | 两张按页码命名的 WebP | 无产物 | 新建目标后拒绝覆盖 |
| 整卷 PDF | 两页均可提取对应译文 | 无产物 | 原地改写目标后拒绝覆盖 |
| 单页 PNG | `660 × 850`，已叠加译文 | 无产物 | 新建目标后拒绝覆盖 |
| 校对 JSON | `new-manga-text-v1`，两页译文正确 | 无产物 | 替换目标文件后拒绝覆盖 |
| LabelPlus TXT | 两页译文顺序正确 | 无产物 | 新建目标后拒绝覆盖 |

15 项全部通过。发生目标变更的五个用例均在原生保存框选定目标后由测试进程变更文件，并验证外部写入的目标文件 SHA-256 一致。测试源图哈希一致，测试库的 SQLite 完整性和外键检查均通过。[最终包 15 项导出回归记录](../../src-tauri/target/portable-export-qa/run-gnuy_dsr/acceptance.json)
