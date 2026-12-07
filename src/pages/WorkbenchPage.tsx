import { useEffect, useState } from 'react';
import { Layers } from 'lucide-react';
import { Card } from '@/components/ui/Card';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { IssueMarkersPanel } from '@/components/workbench/IssueMarkersPanel';
import { RegionInspector } from '@/components/workbench/RegionInspector';
import { RegionListPanel } from '@/components/workbench/RegionListPanel';
import { useWorkbenchShortcuts } from '@/components/workbench/useWorkbenchShortcuts';
import { useWorkbenchState } from '@/components/workbench/useWorkbenchState';
import { WorkbenchCanvas } from '@/components/workbench/WorkbenchCanvas';
import { WorkbenchModals } from '@/components/workbench/WorkbenchModals';
import { WorkbenchPageList } from '@/components/workbench/WorkbenchPageList';
import { WorkbenchToolbar } from '@/components/workbench/WorkbenchToolbar';
import { exportSinglePagePng } from '@/lib/exportSinglePagePng';
import { parsePageRange } from '@/lib/pageRange';
import { currentActivity, setActivity, whenIdle } from '@/lib/workbenchActivity';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';

interface WorkbenchPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  targetPage?: { bookId: string; pageIndex: number; seq: number } | null;
  onConsumeTargetPage?: () => void;
  onSelectBook: (bookId: string) => void;
  onRefreshBooks: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchPage({
  books, selectedBookId, targetPage, onConsumeTargetPage, onSelectBook, onRefreshBooks, onNotify,
}: WorkbenchPageProps) {
  const [glossaryOpen, setGlossaryOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [textExchangeOpen, setTextExchangeOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [promoteOpen, setPromoteOpen] = useState(false);
  const [resetConfirmOpen, setResetConfirmOpen] = useState(false);
  const [hasHttpInpaint, setHasHttpInpaint] = useState(false);
  const st = useWorkbenchState(selectedBookId, onNotify);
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

  useWorkbenchShortcuts({
    enabled: !!activeBook,
    pageLocked: st.activePage?.page_locked ?? false,
    blocked: st.blocked,
    onStepPage: st.stepPage,
    onStepRegion: st.stepRegion,
    onFlushInspector: st.flushInspector,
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

  const regionJob = async (rid: string, run: () => Promise<unknown>, reload: () => Promise<void>, done: string) => {
    await whenIdle();
    if (st.blocked || currentActivity()) return;
    setActivity('region'); st.setBusyRegionId(rid);
    try {
      await run();
      if (st.activePage) st.clearPageHistory(st.activePage.id);
      await reload();
      onNotify('info', done);
    } catch (err) { onNotify('error', String(err)); } finally { setActivity(null); st.setBusyRegionId(null); }
  };
  const handleReInpaint = (rid: string, engine: 'lama' | 'http_plugin' = 'lama') =>
    regionJob(rid, () => api.reInpaintRegion(rid, engine), () => st.loadBookPages(activeBook.id),
      engine === 'http_plugin' ? '已完成单框 AI 重绘' : '已完成单框强制 LaMa 重擦');
  const handleOcr = (rid: string) =>
    regionJob(rid, () => api.ocrSingleRegion(rid),
      async () => { if (st.activePage) await st.loadRegions(st.activePage.id); }, '已完成单框 OCR 识别');
  const handleRetranslate = (rid: string) =>
    regionJob(rid, () => api.retranslateRegion(rid, st.templateId || undefined, st.providerId || undefined),
      async () => { if (st.activePage) await st.loadRegions(st.activePage.id); }, '已完成单框重译');

  return (
    <div className="flex h-full flex-col gap-3">
      <WorkbenchToolbar
        title={activeBook.title} isQuickWorkspace={activeBook.is_quick_workspace}
        progressText={st.progressText} pipelineProgress={st.pipelineProgress}
        templates={st.templates} providers={st.providers} templateId={st.templateId} providerId={st.providerId}
        pipelineMode={st.pipelineMode} pageRangeText={st.pageRangeText} pageRangeError={parsedRange.error}
        hasActivePage={st.activePage !== null} pageIndex={st.activePageIdx} pageCount={st.pages.length}
        regionCount={st.regions.length} pageLocked={st.activePage?.page_locked ?? false}
        running={st.running} toolMode={st.toolMode} brushRadiusNorm={st.brushRadiusNorm}
        canUndo={st.canUndo && !st.blocked} canRedo={st.canRedo && !st.blocked} selectedCount={st.selectedRegionIds.length}
        onToolModeChange={st.setToolMode} onBrushRadiusChange={st.setBrushRadiusNorm}
        onUndo={() => void st.handleUndoRedo('undo')} onRedo={() => void st.handleUndoRedo('redo')}
        onMergeSelected={() => void st.handleMergeSelected()} onTogglePageLock={() => void st.handleTogglePageLock()}
        onPrevPage={() => st.stepPage(-1)} onNextPage={() => st.stepPage(1)}
        onPrevRegion={() => void st.stepRegion(-1)} onNextRegion={() => void st.stepRegion(1)}
        onOpenShortcuts={() => setShortcutsOpen(true)} onTemplateChange={st.setTemplateId} onProviderChange={st.setProviderId}
        onPipelineModeChange={st.setPipelineMode} onPageRangeChange={st.setPageRangeText}
        onRunBook={() => {
          if (parsedRange.error) { onNotify('error', parsedRange.error); return; }
          void st.runPipeline(() => api.runBookPipeline(
            activeBook.id, st.templateId || undefined, st.providerId || undefined, st.pipelineMode, parsedRange.indices,
          ));
        }}
        onRunPage={() => st.activePage && void st.runPipeline(() => api.runPagePipeline(
          activeBook.id, st.activePage!.id, st.templateId || undefined, st.providerId || undefined, st.pipelineMode,
        ))}
        onRetryFailed={() => void st.runPipeline(() => api.retryFailedPages(activeBook.id, st.templateId || undefined, st.providerId || undefined))}
        onCancel={() => void api.cancelPipeline()}
        onOpenGlossary={() => setGlossaryOpen(true)} onOpenTextExchange={() => setTextExchangeOpen(true)} onOpenExport={() => setExportOpen(true)}
        onReleaseVram={() =>
          void api
            .releaseVram(st.providerId || undefined)
            .then((msg) => onNotify('info', msg || '已释放显存与内存缓存'))
            .catch((err) => onNotify('error', String(err)))
        }
        onPromoteQuick={() => setPromoteOpen(true)} onResetQuick={() => setResetConfirmOpen(true)}
      />

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 lg:grid-cols-[210px_1fr_340px]">
        <WorkbenchPageList
          pages={st.pages} chapters={st.chapters} activePageIdx={st.activePageIdx}
          openIssueCountByPage={openIssueCountByPage} onSelectPage={st.setActivePageIdx}
          onRevealPageSource={(pid) => void api.revealBookSource(activeBook.id, pid).catch((err) => onNotify('error', String(err)))}
        />

        <WorkbenchCanvas
          key={st.activePage?.id} activePage={st.activePage} regions={st.displayRegions}
          pageIssues={pageIssues} fonts={st.fonts} viewMode={st.viewMode} toolMode={st.toolMode}
          brushRadiusNorm={st.brushRadiusNorm} selectedRegionIds={st.selectedRegionIds}
          focusedIssueId={st.focusedIssueId} focusPoint={st.focusPoint} running={st.blocked}
          onViewModeChange={st.setViewMode} onBrushRadiusChange={st.setBrushRadiusNorm}
          onSelectRegions={(ids) => {
            st.setSelectedRegionIds(ids);
            if (ids.length === 1 && st.rightTab === 'issues') st.setRightTab('inspector');
          }}
          onCommitRegionBox={(id, [x, y, w, h]) => {
            const r = st.regions.find((item) => item.id === id);
            if (r) void st.handleUpdateRegion({ ...r, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h, manual_edited: true });
          }}
          onCreateRegionBox={(box) => void st.handleCreateRegionBox(box)}
          onCommitBrushStroke={(pts, radius) => void st.handleCommitBrushStroke(pts, radius)}
          onExportCurrentPng={() => {
            if (!st.activePage) return;
            void st.flushInspector().then(() => exportSinglePagePng(activeBook.title, st.activePage!, st.displayRegions, st.fonts))
              .then((saved) => saved && onNotify('info', `已导出当前页 PNG：${saved}`))
              .catch((err) => onNotify('error', String(err)));
          }}
          onPinIssueAt={(posX, posY, regionId) => {
            st.setPendingIssuePin({ posX, posY, regionId }); st.setRightTab('issues');
            onNotify('info', '已拾取画布坐标，请在右侧问题面板填写备注并确认');
          }}
          onFocusIssue={(issue) => { st.handleJumpToIssue(issue); st.setRightTab('issues'); }}
          onRevealSource={(pid) => void api.revealBookSource(activeBook.id, pid).catch((err) => onNotify('error', String(err)))}
          onReInpaintMissingPage={(pid) => void st.runPipeline(() => api.runPagePipeline(
            activeBook.id, pid, st.templateId || undefined, st.providerId || undefined, 'inpaint',
          ))}
          onMergeSelected={() => void st.handleMergeSelected()}
          onReInpaintRegion={(rid) => void handleReInpaint(rid)}
          onRetranslateRegion={(rid) => void handleRetranslate(rid)}
          onSmartBreakRegion={(rid) => void st.handleSmartBreak(rid)}
          onToggleRegionLock={(r, field) => void st.handleUpdateRegion({ ...r, [field]: !r[field] })}
          onDeleteRegions={(ids) => void st.handleDeleteRegions(ids)}
        />

        <Card className="flex flex-col overflow-hidden">
          <div className="flex items-center gap-1 border-b border-[var(--border)] px-2 py-1.5">
            {([['inspector', '精修属性'], ['list', `气泡 (${st.regions.length})`], ['issues', `问题 (${st.issues.filter((i) => i.state === 'open').length})`]] as const)
              .map(([key, label]) => (
                <Button key={key} size="sm" variant={st.rightTab === key ? 'primary' : 'ghost'} onClick={() => st.setRightTab(key)}>{label}</Button>
              ))}
          </div>
          {st.rightTab === 'inspector' && (
            <RegionInspector
              regions={st.regions} selectedIds={st.selectedRegionIds} fonts={st.fonts}
              pageLocked={st.activePage?.page_locked ?? false} running={st.blocked} busyRegionId={st.busyRegionId}
              onUpdateRegion={(next) => st.handleUpdateRegion(next)} onLivePreviewChange={st.setLiveRegionOverride}
              registerFlush={st.registerInspectorFlush} onApplyStyleToPage={(r) => st.handleApplyStyleToPage(r)}
              onSmartBreak={(rid) => void st.handleSmartBreak(rid, false)} onStripBreaks={(rid) => void st.handleSmartBreak(rid, true)}
              onReInpaint={(rid, engine) => void handleReInpaint(rid, engine)}
              onOcrRegion={(rid) => void handleOcr(rid)} onRetranslate={(rid) => void handleRetranslate(rid)}
              hasHttpInpaint={hasHttpInpaint} onMergeSelected={() => void st.handleMergeSelected()}
              onDeleteSelected={() => void st.handleDeleteRegions(st.selectedRegionIds)}
            />
          )}
          {st.rightTab === 'list' && (
            <RegionListPanel
              regions={st.regions} selectedIds={st.selectedRegionIds} pageLocked={(st.activePage?.page_locked ?? false) || st.blocked}
              busyRegionId={st.busyRegionId} onSelectRegions={st.setSelectedRegionIds}
              onMergeSelected={() => void st.handleMergeSelected()} onDeleteSelected={() => void st.handleDeleteRegions(st.selectedRegionIds)}
              onReInpaint={(rid) => void handleReInpaint(rid)} onOcrRegion={(rid) => void handleOcr(rid)}
              onRetranslate={(rid) => void handleRetranslate(rid)}
            />
          )}
          {st.rightTab === 'issues' && (
            <IssueMarkersPanel
              issues={st.issues} pages={st.pages} activePageId={st.activePage?.id ?? null} focusedIssueId={st.focusedIssueId}
              pendingPin={st.pendingIssuePin} onCancelPin={() => st.setPendingIssuePin(null)}
              onCreateIssue={(input) => void st.handleCreateIssue(input)}
              onUpdateIssue={(id, kind, note, state) => void st.handleUpdateIssue(id, kind, note, state)}
              onDeleteIssue={(id) => void st.handleDeleteIssue(id)} onJumpToIssue={st.handleJumpToIssue}
            />
          )}
        </Card>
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
    </div>
  );
}
