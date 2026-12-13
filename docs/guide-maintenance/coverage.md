# 功能覆盖矩阵

实测指在隔离样书执行了所列操作。界面核对指查看过控件或弹窗，未必已执行写入。源码核对为按对应处理逻辑撰写。覆盖项按功能组统计，不把本表当作每个按钮均完成动态测试的证明。

|模块|功能与边界|源码依据（相对仓库根）|章节|验证方式及覆盖状态|
|---|---|---|---|---|
|版本|启动、便携目录、运行库|src-tauri/tauri.conf.json、tools/build_portable.mjs|01–02|便携实测，安装向导未试|
|书架|状态、搜索、筛选、批量移除|src/pages/BookshelfPage.tsx|06、15d|界面核对，删除未执行|
|书架|标签、备注、空书和首章|src/components/bookshelf/BookFormModal.tsx、TagManagerModal.tsx|06|源码核对|
|原图|文件夹、散图、压缩包、PDF|src-tauri/src/media/importer_scan.rs、pdf_geometry.rs、pdf_raster.rs|03、06、15d|前两种实测，其余源码|
|章节|追加、移动、改名、删除、页序|src/components/bookshelf/BookDetailModal.tsx、ArchiveOrderDialog.tsx|06|详情实测，写操作源码|
|快速区|进入、清空、转存|src/App.tsx、src/components/workbench/WorkbenchToolbar.tsx|06、15d|空区实测，导入入口待查|
|模型|清单、哈希、默认路由|src-tauri/src/ai/registry.rs、engine_hub.rs|04、15b|三类模型实测|
|视觉|检测、识别、图像修补|src-tauri/src/ai/detector_rfdetr.rs、ocr_hayai.rs、src-tauri/src/pipeline/page_stages.rs|04、07、08|自制单页实测|
|翻译|本地供应商、探测、拉取|src/components/settings/ProviderAddForm.tsx、ProvidersSection.tsx、src-tauri/src/ai/provider_probe.rs|05、12|Ollama 实测，其他预设界面核对|
|翻译|提示词、上下文、校对与重试|src-tauri/src/ai/translate.rs、translate_http.rs、translate_parse.rs、translate_retry.rs|05、08、15c|普通自动翻译实测，异常与二次校对源码|
|术语|提取、禁翻、候选确认|src/components/workbench/GlossaryModal.tsx、src-tauri/src/ai/glossary.rs|08|弹窗与源码核对|
|流程|模式、页范围、停止、失败恢复|src-tauri/src/pipeline/page_runner.rs、staggered.rs、retry.rs|07、15e|错峰及部分模式实测，恢复分支源码|
|状态|分支和整页差异|src-tauri/src/db/repo_page_status.rs、schema.rs|07、17|实测及源码|
|进度|阶段、失败定位、用户停止|src/components/workbench/PipelineProgressPanel.tsx|07|进度实测，失败定位源码|
|工作台|选中、移动、缩放、绘框、多选|src/components/workbench/useCanvasStageDrag.ts、WorkbenchCanvas.tsx|09、17|选框实测，其余源码|
|工作台|属性与范围、锁、同步、单框操作|src/components/workbench/RegionInspector.tsx、RegionActionFooter.tsx、numericInput.ts|09、09-fixes|译文编辑和 OCR 实测，其余控件核对|
|工作台|保护逻辑与样式批量覆盖|src-tauri/src/db/repo_regions.rs、src-tauri/src/pipeline/retypeset.rs、region_ops.rs|07、09|源码核对|
|工作台|撤销、重做、笔刷|src/components/workbench/useRegionEdits.ts、usePageHistory.ts、src-tauri/src/pipeline/brush_inpaint.rs|09|文字撤销重做实测，笔刷源码|
|工作台|单页菜单、画布菜单、快捷键|src/components/workbench/PageListContextMenu.tsx、CanvasContextMenu.tsx、useWorkbenchShortcuts.ts|09、17|部分按键与单页菜单实测|
|校对|JSON、LabelPlus、回填|src/components/workbench/TextExchangeModal.tsx|09|两种导出验收通过，回填源码|
|阅读|书签、翻页、回到工作台、滚动|src/components/reader/ReaderToolbar.tsx、useReaderState.ts|10、17|单页实测，双页和条漫源码|
|问题|坐标、整页、消项、重开|src/components/workbench/IssueMarkersPanel.tsx、src/pages/ReaderPage.tsx|09、10|源码核对|
|导出|ZIP、PDF、独立图片、底图回退|src/components/export/ExportBookModal.tsx、src/lib/pageRasterizer.ts、src-tauri/src/export/archive.rs|11、15h|ZIP、PDF、单页 PNG 实测，独立目录源码|
|超分|后端、倍率、图像外发|src-tauri/src/ai/upscale_ort.rs、http_plugin.rs|04、11|源码核对|
|设置 S01–S21|字体、排版、对照、叠层|src/components/settings/TypesetDefaultsCard.tsx、WorkbenchPrefsCard.tsx、FontsManageCard.tsx|12|界面与默认值核对|
|设置 S22–S32|模型选择、插件凭据、流水线、卸载|src/components/settings/ModelsSection.tsx、PipelineDefaultsCard.tsx、src-tauri/src/ai/vram_reclaim.rs|12、13|权重扫描实测，其余源码|
|设置 S33–S45|供应商及模板表单|src/components/settings/ProvidersSection.tsx、ProviderAddForm.tsx、PromptTemplatesSection.tsx|05、08、12|本地卡片实测，其余界面核对|
|设置 S46|备份选择、日志与恢复|src/components/settings/BackupSection.tsx、src-tauri/src/db/backup.rs、backup_restore.rs、restore_swap.rs|14、15h|两种备份及同库含图恢复实测|
|设置 S47–S48|自动字色、固定字色及进阶选项|src/lib/typesetPolicy.ts、src/components/workbench/WorkbenchTranslationSettings.tsx、WorkbenchTranslationAdvanced.tsx|12|面板及写入范围核对|
