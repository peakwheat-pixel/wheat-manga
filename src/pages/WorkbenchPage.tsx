import { TranslationAssist, type AssistHandle } from '@/components/workbench/TranslationAssist';
import { useEffect, useRef, useState } from 'react';
import { Layers } from 'lucide-react';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { nudgeRegionBox } from '@/components/workbench/canvasGeometry';
import { focusTranslationTextarea } from '@/components/workbench/focusTranslationInput';
import { selectionHasLockedRegion } from '@/components/workbench/regionLockCheck';
import { useRawExportConfirm } from '@/components/workbench/useRawExportConfirm';
import { useWorkbenchShortcuts } from '@/components/workbench/useWorkbenchShortcuts';
import { useWorkbenchSidePanels } from '@/components/workbench/useWorkbenchSidePanels';
import { useWorkbenchState } from '@/components/workbench/useWorkbenchState';
import { WorkbenchCanvas } from '@/components/workbench/WorkbenchCanvas';
import { WorkbenchModals } from '@/components/workbench/WorkbenchModals';
import { WorkbenchPageList } from '@/components/workbench/WorkbenchPageList';
import { WorkbenchRightPanel } from '@/components/workbench/WorkbenchRightPanel';
import { WorkbenchToolbar } from '@/components/workbench/WorkbenchToolbar';
import { exportSinglePagePng } from '@/lib/exportSinglePagePng';
import { parsePageRange } from '@/lib/pageRange';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';
import { runRegionJob, type RegionJobKind } from '@/components/workbench/regionJob';

interface WorkbenchPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  targetPage?: { bookId: string; pageIndex: number; seq: number } | null;
  onConsumeTargetPage?: () => void;
  onSelectBook: (bookId: string) => void;
  onRefreshBooks: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
  /** V65 验收开关：数据目录存在标记文件时为 true，本页会故意抛错以验证页面级错误边界 */
  debugThrow?: boolean;
}

export function WorkbenchPage({
  books, selectedBookId, targetPage, onConsumeTargetPage, onSelectBook, onRefreshBooks, onNotify, debugThrow,
}: WorkbenchPageProps) {
  if (debugThrow) {
    throw new Error('V65 页面级错误边界测试');
  }
  const [glossaryOpen, setGlossaryOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [textExchangeOpen, setTextExchangeOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [promoteOpen, setPromoteOpen] = useState(false);
  const [resetConfirmOpen, setResetConfirmOpen] = useState(false);
  const [hasHttpInpaint, setHasHttpInpaint] = useState(false);
  const { leftCollapsed, rightCollapsed, setRightCollapsed, toggleLeft, toggleRight } = useWorkbenchSidePanels();
  const assistRef = useRef<AssistHandle>(null);
  const st = useWorkbenchState(selectedBookId, onNotify);
  const rawConfirm = useRawExportConfirm();
  const activeBook = books.find((b) => b.id === selectedBookId) ?? null;

  useEffect(() => {
    void api.scanModels().then((list) => {
      setHasHttpInpaint(list.some((m) => m.task === 'inpaint' && m.backend === 'http_plugin' && m.weights_ready));
    }).catch(() => undefined);
  }, []);

  useEffect(() => {
    if (!targetPage || targetPage.bookId !== selectedBookId || st.pages.length === 0) return;
    st.setActivePageIdx(Math.min(Math.max(targetPage.pageIndex, 0), st.pages.length - 1));
    onConsumeTargetPage?.();
  }, [targetPage?.seq, selectedBookId, st.pages.length, onConsumeTargetPage]);

  const focusInspectorEditor = () => {
    if (rightCollapsed) setRightCollapsed(false);
    st.setRightTab('inspector');
    focusTranslationTextarea(false);
  };

  useWorkbenchShortcuts({
    enabled: !!activeBook,
    pageLocked: st.activePage?.page_locked ?? false,
    blocked: st.blocked,
    onStepPage: st.stepPage,
    onStepRegion: st.stepRegion,
    onFlushInspector: st.flushInspector,
    onFocusTranslation: focusInspectorEditor,
    onNudgeSelected: (dx, dy) => {
      if (st.selectedRegionIds.length !== 1) return;
      const target = st.regions.find((r) => r.id === st.selectedRegionIds[0]);
      if (!target || target.region_locked) return;
      const [bx, by, bw, bh] = nudgeRegionBox([target.bbox_x, target.bbox_y, target.bbox_w, target.bbox_h], dx, dy);
      void st.handleUpdateRegion({ ...target, bbox_x: bx, bbox_y: by, bbox_w: bw, bbox_h: bh, manual_edited: true });
    },
    onToolModeChange: st.setToolMode,
    onToggleViewMode: () => st.setViewMode((m) => (m === 'clean' ? 'raw' : 'clean')),
  });

  if (!activeBook) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <Layers className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先在书架选择一本书进入工作台</p>
        {books.length > 0 && (
          <Select className="mt-4 w-64" value="" onChange={(e) => e.target.value && onSelectBook(e.target.value)}>
            <option value="">快速选择书籍...</option>
            {books.map((b) => <option key={b.id} value={b.id}>{b.title}</option>)}
          </Select>
        )}
      </Card>
    );
  }

  const parsedRange = parsePageRange(st.pageRangeText, st.pages.length);
  const pageIssues = st.activePage ? st.issues.filter((i) => i.page_id === st.activePage!.id) : [];
  const openIssueCountByPage = new Map<string, number>();
  for (const m of st.issues) {
    if (m.state === 'open') openIssueCountByPage.set(m.page_id, (openIssueCountByPage.get(m.page_id) ?? 0) + 1);
  }

  const regionJob = (rid: string, kind: RegionJobKind, run: () => Promise<unknown>, reload: () => Promise<void>, done: string) =>
    runRegionJob(rid, kind, run, done, {
      blocked: st.blocked, setBusy: st.setBusyRegionId, capture: st.capturePageSnapshot,
      onDone: (before, jobKind) => st.pushExternalHistory(before, jobKind), reload, notify: onNotify,
    });
  const handleReInpaint = (rid: string, engine: 'lama' | 'http_plugin' = 'lama') =>
    regionJob(rid, 'pixels', () => api.reInpaintRegion(rid, engine), () => st.loadBookPages(activeBook.id),
      engine === 'http_plugin' ? '已完成单框 AI 重绘' : '已完成单框强制 LaMa 重擦');
  const provider = st.providers.find(p => p.provider_id === st.providerId);
  const handleRetranslate = async (rid: string) => {
    if (st.savingMode || st.blocked) return;
    await st.flushInspector();
    const row = st.displayRegions.find(r => r.id === rid);
    if (row?.manual_edited && row.translated_text && !window.confirm('此框已人工编辑。确定用新译文替换现有译文？')) return;
    await regionJob(rid, 'external', () => api.retranslateRegion(rid, st.templateId || undefined, provider),
      async () => { await st.loadBookPages(activeBook.id); if (st.activePage) await st.loadRegions(st.activePage.id); }, '已完成单框重译');
  };
  const handleTestProvider = () => st.providerId && void api.testProviderConnection(st.providerId).then((m) => onNotify('info', m)).catch((e) => onNotify('error', String(e)));
  const handleInspectLogs = () => void api.openAppSubdir('logs').catch((e) => onNotify('error', String(e)));
  const handleReleaseVram = () => void api.releaseVram(st.providerId || undefined)
    .then((m) => { void st.refreshVramStatus(); onNotify('info', m || '已释放显存与内存缓存'); }).catch((e) => onNotify('error', String(e)));
  const handleExportPng = (page: typeof st.pages[number]) => {
    void (async () => {
      await st.flushInspector();
      const regs = st.activePage?.id === page.id ? st.displayRegions : await api.listPageRegions(page.id);
      const saved = await exportSinglePagePng(activeBook.title, page, regs, st.fonts, st.typesetPolicy, () => rawConfirm.confirmRaw(page.page_index + 1));
      if (saved) onNotify('info', `已导出第 ${page.page_index + 1} 页 PNG：${saved}`);
    })().catch((err) => onNotify('error', String(err)));
  };

  const gridColsClass = leftCollapsed && rightCollapsed ? 'grid-cols-1'
    : leftCollapsed ? 'md:grid-cols-[minmax(0,1fr)_280px] xl:grid-cols-[minmax(0,1fr)_330px] 2xl:grid-cols-[minmax(0,1fr)_380px]'
    : rightCollapsed ? 'md:grid-cols-[164px_minmax(0,1fr)] xl:grid-cols-[200px_minmax(0,1fr)] 2xl:grid-cols-[224px_minmax(0,1fr)]'
    : 'md:grid-cols-[164px_minmax(0,1fr)_272px] lg:grid-cols-[184px_minmax(0,1fr)_304px] xl:grid-cols-[200px_minmax(0,1fr)_340px] 2xl:grid-cols-[224px_minmax(0,1fr)_380px]';

  return (
    <div className="flex h-full flex-col gap-2">
      <WorkbenchToolbar
        title={activeBook.title} isQuickWorkspace={activeBook.is_quick_workspace} bookLanguageHint={activeBook.language_hint}
        progressText={st.progressText} progressBoard={st.progressBoard} pages={st.pages} vramStatus={st.vramStatus}
        templates={st.templates} providers={st.providers} templateId={st.templateId} providerId={st.providerId}
        savingMode={st.savingMode} onModeChange={st.setTranslationMode}
        assistance={<TranslationAssist ref={assistRef} st={st} bookId={activeBook.id} notify={onNotify} />}
        pipelineMode={st.pipelineMode} pageRangeText={st.pageRangeText} pageRangeError={parsedRange.error}
        hasActivePage={st.activePage !== null} pageIndex={st.activePageIdx} pageCount={st.pages.length}
        regionCount={st.regions.length} pageLocked={st.activePage?.page_locked ?? false}
        running={st.running} toolMode={st.toolMode} brushRadiusNorm={st.brushRadiusNorm}
        canUndo={st.canUndo && !st.blocked} canRedo={st.canRedo && !st.blocked} selectedCount={st.selectedRegionIds.length}
        selectionHasLock={selectionHasLockedRegion(st.regions, st.selectedRegionIds)}
        leftCollapsed={leftCollapsed} rightCollapsed={rightCollapsed}
        onToggleLeft={toggleLeft} onToggleRight={toggleRight}
        onToolModeChange={st.setToolMode} onBrushRadiusChange={st.setBrushRadiusNorm}
        onUndo={() => void st.handleUndoRedo('undo')} onRedo={() => void st.handleUndoRedo('redo')}
        onMergeSelected={() => void st.handleMergeSelected()} onTogglePageLock={() => void st.handleTogglePageLock()}
        onPrevPage={() => st.stepPage(-1)} onNextPage={() => st.stepPage(1)}
        onPrevRegion={() => void st.stepRegion(-1)} onNextRegion={() => void st.stepRegion(1)}
        onOpenShortcuts={() => setShortcutsOpen(true)} onTemplateChange={st.setTemplateId} onProviderChange={st.handleProviderChange} onApplyBasaltPlan={(id, tpl) => void st.applyBasaltPlanPreset(id, activeBook.language_hint, tpl)}
        onPipelineModeChange={st.setPipelineMode} onPageRangeChange={st.setPageRangeText}
        onRunBook={() => {
          if (parsedRange.error) { onNotify('error', parsedRange.error); return; }
          void st.runPipeline(() => api.runBookPipeline(activeBook.id, st.templateId || undefined, provider, st.pipelineMode, parsedRange.indices), st.pipelineMode, parsedRange.indices?.length ?? st.pages.length);
        }}
        onRunPage={() => st.activePage && void st.runPipeline(() => api.runPagePipeline(activeBook.id, st.activePage!.id, st.templateId || undefined, provider, st.pipelineMode), st.pipelineMode, 1)}
        onRetryFailed={() => void st.runPipeline(() => api.retryFailedPages(activeBook.id, st.templateId || undefined, provider), 'full')}
        onCancel={() => void api.cancelPipeline()} onOpenGlossary={() => setGlossaryOpen(true)}
        onOpenTextExchange={() => setTextExchangeOpen(true)} onOpenExport={() => setExportOpen(true)}
        onReleaseVram={handleReleaseVram} onDismissProgress={st.dismissProgress} onJumpToPageId={st.jumpToPageId}
        onPromoteQuick={() => setPromoteOpen(true)} onResetQuick={() => setResetConfirmOpen(true)}
      />

      <div className={`grid min-h-0 min-w-0 flex-1 grid-cols-1 gap-2 ${gridColsClass}`}>
        {!leftCollapsed && (
          <WorkbenchPageList
            pages={st.pages} chapters={st.chapters} activePageIdx={st.activePageIdx} running={st.blocked}
            openIssueCountByPage={openIssueCountByPage} onSelectPage={st.setActivePageIdx}
            onRunPageMode={(page, mode) => void st.runPipeline(
              () => api.runPagePipeline(activeBook.id, page.id, st.templateId || undefined, provider, mode),
              mode,
              1,
            )}
            onTogglePageLock={(page) => void st.togglePageLockFor(page)}
            onExportPagePng={handleExportPng}
            onRevealPageSource={(pid) => void api.revealBookSource(activeBook.id, pid).catch((err) => onNotify('error', String(err)))}
          />
        )}

        <WorkbenchCanvas
          key={st.activePage?.id} activePage={st.activePage} regions={st.displayRegions}
          pageIssues={pageIssues} fonts={st.fonts} typesetPolicy={st.typesetPolicy}
          viewMode={st.viewMode} compareMode={st.compareMode}
          showText={st.showText} showBoxes={st.showBoxes} showIssues={st.showIssues}
          toolMode={st.toolMode}
          brushRadiusNorm={st.brushRadiusNorm} selectedRegionIds={st.selectedRegionIds}
          focusedIssueId={st.focusedIssueId} focusPoint={st.focusPoint} running={st.blocked}
          onViewModeChange={st.setViewMode} onCompareModeChange={st.setCompareMode}
          onToggleShowText={st.toggleShowText} onToggleShowBoxes={st.toggleShowBoxes}
          onToggleShowIssues={st.toggleShowIssues} onChangeFontSizeOffset={st.setFontSizeOffset}
          onResetFontSizeOffset={st.resetFontSizeOffset} onChangeBoxPaddingPx={st.setBoxPaddingPx}
          onResetBoxPaddingPx={st.resetBoxPaddingPx} onBrushRadiusChange={st.setBrushRadiusNorm}
          onTestProvider={handleTestProvider} onInspectLogs={handleInspectLogs}
          onSelectRegions={(ids) => {
            st.setSelectedRegionIds(ids);
            if (ids.length === 1 && st.rightTab === 'issues') st.setRightTab('inspector');
          }}
          onEditRegionText={() => focusInspectorEditor()}
          onCommitRegionBox={(id, [x, y, w, h]) => {
            const r = st.regions.find((item) => item.id === id);
            if (r) void st.handleUpdateRegion({ ...r, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h, manual_edited: true });
          }}
          onCreateRegionBox={(box) => void st.handleCreateRegionBox(box)}
          onCommitBrushStroke={(pts, radius) => void st.handleCommitBrushStroke(pts, radius)}
          onExportCurrentPng={() => st.activePage && handleExportPng(st.activePage)}
          onPinIssueAt={(posX, posY, regionId) => {
            st.setPendingIssuePin({ posX, posY, regionId });
            if (rightCollapsed) setRightCollapsed(false);
            st.setRightTab('issues');
            onNotify('info', '已拾取画布坐标，请在右侧问题面板填写备注并确认');
          }}
          onFocusIssue={(issue) => {
            st.handleJumpToIssue(issue);
            if (rightCollapsed) setRightCollapsed(false);
            st.setRightTab('issues');
          }}
          onRevealSource={(pid) => void api.revealBookSource(activeBook.id, pid).catch((err) => onNotify('error', String(err)))}
          onReInpaintMissingPage={(pid) => void st.runPipeline(() => api.runPagePipeline(
            activeBook.id, pid, st.templateId || undefined, provider, 'inpaint',
          ))}
          onMergeSelected={() => void st.handleMergeSelected()}
          onReInpaintRegion={(rid) => void handleReInpaint(rid)}
          onRetranslateRegion={(rid) => void handleRetranslate(rid)}
          onSmartBreakRegion={(rid) => void st.handleSmartBreak(rid)}
          onToggleRegionLock={(r, field) => void st.handleUpdateRegion({ ...r, [field]: !r[field] })}
          onDeleteRegions={(ids) => void st.handleDeleteRegions(ids)}
        />

        {!rightCollapsed && (
          <WorkbenchRightPanel
            activeBook={activeBook} rightTab={st.rightTab} regions={st.regions} selectedRegionIds={st.selectedRegionIds}
            fonts={st.fonts} typesetPolicy={st.typesetPolicy} settingsMap={st.settingsMap}
            pages={st.pages} activePage={st.activePage} issues={st.issues}
            focusedIssueId={st.focusedIssueId} pendingPin={st.pendingIssuePin}
            blocked={st.blocked} canQueueLayout={st.canQueueLayout} busyRegionId={st.busyRegionId} hasHttpInpaint={hasHttpInpaint}
            onTabChange={st.setRightTab} onSelectRegions={st.setSelectedRegionIds}
            onUpdateRegion={st.handleUpdateRegion} onLivePreviewChange={st.setLiveRegionOverride}
            registerInspectorFlush={st.registerInspectorFlush} onApplyStyleToPage={(r, incFs) => st.handleApplyStyleToPage(r, incFs)}
            onSmartBreak={(rid, stripOnly) => void st.handleSmartBreak(rid, stripOnly)}
            onReInpaint={(rid, engine) => void handleReInpaint(rid, engine)}
            onOcrRegion={(rid) => assistRef.current?.ocr(rid)} onRetranslate={(rid) => void handleRetranslate(rid)}
            onMergeSelected={() => void st.handleMergeSelected()}
            onDeleteSelected={() => void st.handleDeleteRegions(st.selectedRegionIds)}
            onUpdateSetting={st.updateSetting} onChangeFontSizeOffset={st.setFontSizeOffset}
            onResetFontSizeOffset={st.resetFontSizeOffset} onChangeBoxPaddingPx={st.setBoxPaddingPx}
            onResetBoxPaddingPx={st.resetBoxPaddingPx}
            onApplyTypesetToAll={(scope, overrideManual) => void st.handleApplyTypesetSettings(scope, overrideManual)}
            onUpdateBookOptions={(lh, sp) => void api.updateBookOptions(activeBook.id, lh, sp).then(() => onRefreshBooks()).then(() => onNotify('info', '已更新当前书籍语言/拟声词策略')).catch((e) => onNotify('error', String(e)))}
            onCancelPin={() => st.setPendingIssuePin(null)}
            onCreateIssue={(input) => st.handleCreateIssue(input)} onNotify={onNotify}
            onUpdateIssue={(id, kind, note, state) => void st.handleUpdateIssue(id, kind, note, state)}
            onDeleteIssue={(id) => void st.handleDeleteIssue(id)} onJumpToIssue={st.handleJumpToIssue}
          />
        )}
      </div>

      <WorkbenchModals
        activeBook={activeBook} pages={st.pages} issues={st.issues} providerId={st.providerId}
        glossaryOpen={glossaryOpen} exportOpen={exportOpen} textExchangeOpen={textExchangeOpen}
        shortcutsOpen={shortcutsOpen} promoteOpen={promoteOpen} resetConfirmOpen={resetConfirmOpen}
        onCloseGlossary={() => setGlossaryOpen(false)} onCloseExport={() => setExportOpen(false)}
        onCloseTextExchange={() => setTextExchangeOpen(false)} onCloseShortcuts={() => setShortcutsOpen(false)}
        onClosePromote={() => setPromoteOpen(false)} onCloseResetConfirm={() => setResetConfirmOpen(false)}
        onPushHistory={st.pushPageHistory}
        onAfterTextImport={async () => { await st.loadBookPages(activeBook.id); if (st.activePage) await st.loadRegions(st.activePage.id); }}
        onConfirmResetQuick={async () => {
          setResetConfirmOpen(false);
          try {
            await api.resetQuickWorkspace();
            await st.loadBookPages(activeBook.id);
            await onRefreshBooks();
            onNotify('info', '已清空快速翻译工作区');
          } catch (err) { onNotify('error', String(err)); }
        }}
        onRefreshBooks={onRefreshBooks} onSelectBook={onSelectBook} onNotify={onNotify}
      />
      {rawConfirm.dialog}
    </div>
  );
}
