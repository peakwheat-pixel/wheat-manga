# 设置中心审计与验收 · 2026-12-13

## 结论与计数

本次按 Rust 通用写入白名单核对 39 个独立偏好键，前后均为 39 个，未增删或合并数据库键。设置中心原先可改 35 个，现可改 38 个。沿用原文字色、固定字色和工作台默认模板从工作台补入设置中心。二次校对保留在任务工具栏。供应商记录、插件凭据、模板实体和一次性操作单列，避免把每条记录或同键的滑块与输入框重复计算。

按每键最主要问题分类，未发现完全无消费者的键。原来 2 个渲染偏好在特定条件下被覆盖（固定字号、默认描边色），3 个值域或输入不完整（行高、描边宽、闲置秒数），4 个模型选择缺少异常恢复，1 个默认服务可能被删除。以上 10 项均已调整。其余 29 项未发现同类键级缺陷，不能据此认定全部真实运行通过。另有跨键的加载、保存、错误提示和草稿问题，不计入上述数字。发现的 2 处不可达成功提示已修复。没有新增模拟功能。

原来 4 个大标签合并了无关操作。现在使用 8 个分类，桌面左侧导航，窄窗口换行。关键词搜索定位到分类，未实现逐控件高亮。保留既有帮助主题。普通偏好自动保存，模板和供应商手动提交。切换设置分类保留编辑表单，离开设置一级页仍须先提交。未增加全局重置，避免混淆服务授权、模型与用户内容。画布重置仅逐键写入 5 项，失败项单独恢复，未承诺原子重置。

## 逐键路径

下表全为应用级偏好。布尔默认值用 true/false 表示。写入链为 src/components/settings 中对应卡片 → useSettingsData 或工作台 useWorkbenchConfig → settingWrites → src/lib/tauri.ts → src-tauri/src/commands/settings.rs 的 set_setting_value → settings_validation.rs → db/repo_settings.rs → SQLite app_settings.value_json。默认来自 db/schema.rs 或消费者回退。类型与范围以后端校验为准。

排版入口 TypesetDefaultsCard，按 src/lib/typesetPolicy.ts 与 typesetBox.ts 解析，供工作台、阅读器、导出重新加载和绘制。db/typeset_defaults.rs 也参与新框初始化。画布入口 WorkbenchPrefsCard，重新进入工作台读取。模型和策略分别见 ModelsSection、PipelineDefaultsCard。整卷策略和模型在 pipeline/orchestrator.rs 与 staggered.rs 取值，翻译配置还可按页解析。活动期间相关分类只读，翻译偏好写入使用任务锁。此保护未将整个软件改为全量任务快照。

V1 仅追到业务代码，V2 有相关单元、输入或校验测试，V3 有模块集成证据，V4 有该项的实机操作。测试等级限于表内所述路径，V3 绘制采用真实排版函数及记录调用的 Canvas 替身。未逐项实测的 38 键仍需环境验收。

|键|名称|默认及范围|消费位置|证据|行为和处理|
|---|---|---|---|---|---|
|inpaint.strategy|擦除策略|lama / auto / solid_fill|region_ops::resolve_inpaint_strategy|V1|整卷和单框读取，强制本地重擦另行选模|
|inpaint.mask_dilate_offset|掩膜扩展|0，整数 −6…12 px|region_ops::resolve_mask_dilate_offset|V2|精确输入、去重及失败回滚|
|detector.conf_threshold|检测阈值|0.28，0.15…0.65|page_stages → detector_rfdetr::set_conf_threshold|V2|注明仅 RF-DETR，RT-DETR 用清单阈值|
|default.sfx_policy|拟声词|skip / translate|BookshelfPage → books::normalize_import_opts|V1|仅新导入默认，书籍选项优先|
|vram.idle_auto_release_secs|闲置释放|300 秒，0 关闭或 60…3600|idle_reaper::read_idle_release_secs|V3|原来只能写 0/300，增加秒数，重开为 300|
|vram.auto_unload_llm_on_book_done|整卷卸载|false|vram_reclaim::read_auto_unload_on_book_done|V2|说明本机模型与云端差别|
|vram.kill_llm_on_idle|结束本机服务|false|idle_reaper::run_idle_release_tick|V2|闲置关闭时禁用，只处理软件启动的服务|
|translation.active_provider_id|默认服务|ollama-local，标识 1…64 位|useWorkbenchConfig → region_ops::resolve_llm_config|V3|禁止删除默认项，缺失时显式重选|
|translation.active_template_id|工作台默认模板|未设置取首项，字符串 ≤256|useWorkbenchConfig → page_translate → resolve_template|V2|新增设置入口，工作台仍能更新。保存的 ID 不存在时回退首项|
|translation.high_quality|二次校对|false|region_ops::resolve_llm_config → review_translation|V3|保留工作台入口，局部测试服务验证二稿与回退|
|translation.timeout_secs|请求超时|120，整数 15…600 秒|region_ops::resolve_llm_config → translate_http|V2|允许输入完整区间，越界不写|
|model.active.detector|检测插件|空为自动|resolve_active_models → EngineHub::get_detector_with_pref|V2|自动选 RF-DETR，RT-DETR 需指定|
|model.active.ocr|识别插件|空为自动|resolve_active_models → get_ocr_with_pref|V2|Hayai，自动优先 v2.7|
|model.active.inpaint|擦除插件|空为自动|page_runner → get_inpainter_with_pref|V2|默认本地 LaMa，HTTP 指定需确认|
|model.active.upscale|超分插件|空为自动|commands/export.rs → get_upscaler_with_pref|V2|启用超分才用，自动时 ORT 优先，可能回退 HTTP|
|typeset.default_font_family|对白字体|空跟随自动策略，≤256 字符|resolveConfiguredFamily|V2|优先使用文本框显式字体，缺失显示名称|
|typeset.default_font_size|固定字号|26，8…180 px|effectiveFontSize → drawRegionTextOnCanvas|V3|原渲染优先旧字号或自动，修复并验证 28/42 px|
|typeset.default_writing_mode|排版方向|auto / horizontal / vertical|typesetBox::resolveEffectiveWritingMode|V2|沿用原方向或指定全局方向|
|typeset.default_line_height|行高|1.15，0.8…3|textTypesetter::effectiveLh|V2|原界面最高 2.5，统一范围。旧框已有显式行高时保留|
|typeset.default_stroke_width|描边宽度|3，0…12 px|resolveEffectiveStroke|V2|原界面最高 10，渲染按页缩放并限制上限 8|
|typeset.default_stroke_color|描边颜色|#ffffff，#RRGGBB|resolveEffectiveStroke → drawRegionTextOnCanvas|V2|零宽占位色曾遮蔽默认色，现按实际字色保护对比度|
|typeset.default_text_align|文字对齐|center，可选 start/end|typesetBox::resolveEffectiveTextAlign|V1|行内对齐|
|typeset.default_block_align|块对齐|center，可选 start/end|typesetBox::resolveEffectiveBlockAlign|V2|保留人工 style_json|
|typeset.auto_text_color|原文字色|true|typesetBox::resolveEffectiveTextColor|V3|补充入口，开启时禁用固定色|
|typeset.default_text_color|固定字色|#000000，#RRGGBB|resolveEffectiveTextColor → drawRegionTextOnCanvas|V3|关闭沿用后生效，手工颜色保留|
|typeset.auto_font_enabled|自动择字|true|resolveConfiguredFamily → pickAutoCustomFont|V2|无显式字体时自动选外置字体|
|typeset.narration_font_family|旁白字体|空跟随主字体，≤256 字符|resolveConfiguredFamily|V2|非拟声词的气泡外文字|
|typeset.sfx_font_family|拟声词字体|空跟随主字体，≤256 字符|resolveConfiguredFamily|V2|仅拟声词|
|typeset.auto_font_size|自动字号|true|effectiveFontSize → computeAutoFontSize|V4|实机关闭并重启，仍显示固定 26 px；图像绘制另做函数测试|
|typeset.font_size_offset|自动字号偏移|0，−20…20 px|autoFontFit::computeAutoFontSize|V2|固定字号不再叠加自动偏移|
|typeset.box_padding_px|气泡扩缩|0，−40…80 px|typesetBox::resolveEffectiveBoxPx|V2|影响排版与命中区域，区域锁优先|
|typeset.default_stroke_enabled|默认描边|true|resolveEffectiveStroke|V2|关闭时保留显式描边|
|typeset.auto_bold|全局粗体|false|textTypesetter::boldPrefix|V1|全局渲染偏好，不写回原文|
|glossary.auto_extract_on_book_run|整卷术语建议|true|auto_glossary::should_run_auto_glossary|V1|术语表非空时跳过|
|workbench.default_view_mode|底图|clean / raw|parseWorkbenchPrefs → useWorkbenchConfig|V2|清理图缺失按阅读路径回退|
|workbench.default_compare_mode|对照|single / side_by_side / top_bottom|parseWorkbenchPrefs → WorkbenchCanvas|V2|单画布、左右或上下|
|workbench.default_show_text|译文层|true|useWorkbenchConfig → showText|V2|画布偏好组可恢复|
|workbench.default_show_boxes|气泡框|true|useWorkbenchConfig → showBoxes|V2|工作台切换同步记忆|
|workbench.default_show_issues|问题打点|true|useWorkbenchConfig → showIssues|V2|仅影响显示，不删标记|

## 其他配置与操作

|对象|持久化和实际消费者|处理及证据|
|---|---|---|
|供应商 ID、名称、地址、模型|translation.providers → region_ops::resolve_llm_config → ai/translate.rs|ProviderAddForm 校验重复 ID、空字段、地址。ProvidersSection 显式保存，后端端点规范化。V2|
|VLM、关闭思考|同一记录，page_translate 与 ai/translate.rs|预设 Ollama 开、Sakura 与云端关。改地址撤销旧草稿授权。关闭 VLM 不附图。关闭思考按服务能力尝试降级。V2，未发送真实图|
|本机启动命令|同一记录，ai/llm_autostart.rs 按 origin 查询|仅回环地址可编辑，地址变化清空草稿。不要在命令中填写密钥。未拉起用户服务。V2|
|供应商密钥、HTTP 插件凭据|security/endpoint.rs 绑定端点，credentials 经 Windows Keyring，插件另按任务及 ID 区分|表单切换预设清除旧密钥，禁删默认服务，插件保存后更新对应行。V2，未操作真实凭据|
|连接、模型列表|ai/provider_probe.rs|请求 /models，404 或 405 可回退一次最小聊天请求。过期响应不覆盖新草稿，成功不表示翻译和视觉可用。V2|
|模板名称、分类、系统指令、补充指令|prompt_templates → repo_glossary → region_ops::resolve_template → ai/translate.rs|分类为元数据。可复制内置、编辑自定义、选择工作台默认、确认删除，失败保留草稿。V2|
|字体与模型扫描|list_fonts、scan_models → 目录扫描、注册表与 EngineHub|延迟加载，失败单独重试。兼容性与真实推理分开。HTTP 插件用于图像处理，显式选择前提示目标来源。V2|
|备份包含底图、整库恢复|BackupSection → commands/settings.rs → db/backup|包含底图是当次选项，默认关。恢复后清除旧状态，保留来源信任确认。隔离恢复与损坏拒绝测试 V3|
|打开目录、复制或清空错误日志|open_app_subdir、getRecentErrorLogs、clearErrorLogs|保留固定目录类型，复制前提示隐私，清空二次确认。V1，未清空用户日志|

## 测试证据与边界

- npm run typecheck、npm run build、cargo check --manifest-path src-tauri/Cargo.toml 及附加 --features cuda 均通过。Vite 主包超过 500 kB，有体积警告。
- npm run test:web 通过 76 项 Node 和 84 项 Vitest。tools/web-tests/typesetAuto.test.ts 检查固定字号、锁与描边。ui/settingsCenter.test.tsx 检查回滚、延迟加载、模板、缺失模型、任务保护及绘制。ui/providerSettings.test.tsx 和 ui/pipelineSettings.test.tsx 检查草稿、隐私、参数与联动。IPC 使用测试替身。
- cargo test --manifest-path src-tauri/Cargo.toml 通过 250 项，0 失败。按原配置忽略 test_real_gpu_models_smoke 及 pdf_search_reader_gate。重点证据为 settings_model_compatibility、default_provider_is_protected_before_secret_deletion、g11_commands、g4_pipeline、test_idle_release_setting_hub_and_reaper、test_backup_restore_and_corrupt_rejection、test_retypeset_applies_settings_and_respects_locks。
- 实机抽查使用独立 portable.flag、空书库和 CPU 调试程序，默认 1360×860 窗口检查排版、流水线及关闭自动字号后重启。未留存截图。其后增加的任务保护和模型校验以回归测试为准。未覆盖全分辨率、缩放、深色主题或全链路真实漫画导出。
- 未修改模型推理或预处理，未执行黄金页对拍。CUDA 仅编译验证。未使用付费接口、私人漫画或真实密钥。未测试退出进程瞬间仍在队列中的写入，保存时请等待提示结束。工作台保存失败会提示仅本次有效。阅读器、导出、书架和设置页共用的 getSettingsMap 已等待写队列。尚未实测带真实漫画的快速切页。
- 阅读记忆、导出格式、精修快捷操作、书籍术语保留原场景。未增加缺少真实后端能力的 GPU 限额、精度切换、通用 OCR 参数或请求采样参数。参考上述限制，可进入隔离打包测试，不能据此认定全部设置达到 V5。未打包、提交或推送。初审 ed267ef46b1949d68497fecfee6d5edf 发现两个跨页时序问题。扩展写入范围后，复审及最终验收见工作流 6f2c912c58cf4a2aaf1c90d93d0f34cf。


## 独立初审后的修复

1. 初审发现快速切页后，阅读器与导出直接调用 IPC，可能早于第二项偏好入库。src/lib/tauri.ts 的 getSettingsMap、备份创建及相关列表现在通过 preferenceBarrier.ts 等待已排队写入。
2. 初审发现重新进入设置后，局部 pending 计数不包含上一次挂载遗留的写入。恢复现在同步封闭共享队列，先排空旧写入，再调用恢复 IPC。期间拒绝重复恢复与新写入，成功和异常均解除限制。
3. tools/web-tests/ui/preferenceBarrier.test.tsx 另有 3 项延迟 IPC 专项测试通过，覆盖跨页读取、恢复前后写入与异常解锁。实机测试库另经 SQLite 只读核实，书籍数为 0，typeset.auto_font_size 为 false，integrity_check 返回 ok。
