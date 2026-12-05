import { useEffect, useState } from 'react';
import { Layers, Lock } from 'lucide-react';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { IssueMarkersPanel } from '@/components/workbench/IssueMarkersPanel';
import { RegionInspector } from '@/components/workbench/RegionInspector';
import { RegionListPanel } from '@/components/workbench/RegionListPanel';
import { useWorkbenchState } from '@/components/workbench/useWorkbenchState';
import { WorkbenchCanvas } from '@/components/workbench/WorkbenchCanvas';
import { WorkbenchToolbar } from '@/components/workbench/WorkbenchToolbar';
import { currentActivity, setActivity, whenIdle } from '@/lib/workbenchActivity';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  targetPage?: { bookId: string; pageIndex: number; seq: number } | null;
  onConsumeTargetPage?: () => void;
  onSelectBook: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchPage({
  books,
  selectedBookId,
  targetPage,
  onConsumeTargetPage,
  onSelectBook,
  onNotify,
}: WorkbenchPageProps) {
  const [glossaryOpen, setGlossaryOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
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
    const idx = Math.min(Math.max(targetPage.pageIndex, 0), st.pages.length - 1);
    st.setActivePageIdx(idx);
    onConsumeTargetPage?.();
  }, [targetPage?.seq, selectedBookId, st.pages.length, onConsumeTargetPage]);

  if (!activeBook) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <Layers className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先在书架选择一本书进入工作台</p>
        {books.length > 0 && (
          <Select className="mt-4 w-64" value="" onChange={(e) => e.target.value && onSelectBook(e.target.value)}>
            <option value="">快速选择书籍...</option>
            {books.map((b) => (
              <option key={b.id} value={b.id}>{b.title}</option>
            ))}
          </Select>
        )}
      </Card>
    );
  }

  const pageIssues = st.activePage ? st.issues.filter((i) => i.page_id === st.activePage!.id) : [];
  const openIssueCountByPage = new Map<string, number>();
  for (const m of st.issues) {
    if (m.state === 'open') {
      openIssueCountByPage.set(m.page_id, (openIssueCountByPage.get(m.page_id) ?? 0) + 1);
    }
  }

  // 输入框失焦会先触发一次保存：等它落库再执行，否则这次点击会被静默丢弃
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
  const handleReInpaintRegion = (rid: string, engine: 'lama' | 'http_plugin' = 'lama') =>
    regionJob(rid, () => api.reInpaintRegion(rid, engine), () => st.loadBookPages(activeBook.id),
      engine === 'http_plugin' ? '已完成单框 AI 重绘' : '已完成单框强制 LaMa 重擦');
  const handleRetranslateRegion = (rid: string) =>
    regionJob(rid, () => api.retranslateRegion(rid, st.templateId || undefined, st.providerId || undefined),
      async () => { if (st.activePage) await st.loadRegions(st.activePage.id); }, '已完成单框重译');

  return (
    <div className="flex h-full flex-col gap-3">
      <WorkbenchToolbar
        title={activeBook.title}
        progressText={st.progressText}
        templates={st.templates}
        providers={st.providers}
        templateId={st.templateId}
        providerId={st.providerId}
        hasActivePage={st.activePage !== null}
        pageLocked={st.activePage?.page_locked ?? false}
        running={st.running}
        toolMode={st.toolMode}
        canUndo={st.canUndo && !st.blocked}
        canRedo={st.canRedo && !st.blocked}
        selectedCount={st.selectedRegionIds.length}
        onToolModeChange={st.setToolMode}
        onUndo={() => void st.handleUndoRedo('undo')}
        onRedo={() => void st.handleUndoRedo('redo')}
        onMergeSelected={() => void st.handleMergeSelected()}
        onTogglePageLock={() => void st.handleTogglePageLock()}
        onTemplateChange={st.setTemplateId}
        onProviderChange={st.setProviderId}
        onRunBook={() => void st.runPipeline(() => api.runBookPipeline(activeBook.id, st.templateId || undefined, st.providerId || undefined))}
        onRunPage={() => st.activePage && void st.runPipeline(() => api.runPagePipeline(activeBook.id, st.activePage!.id, st.templateId || undefined, st.providerId || undefined))}
        onRetryFailed={() => void st.runPipeline(() => api.retryFailedPages(activeBook.id, st.templateId || undefined, st.providerId || undefined))}
        onCancel={() => void api.cancelPipeline()}
        onOpenGlossary={() => setGlossaryOpen(true)}
        onOpenExport={() => setExportOpen(true)}
        onReleaseVram={async () => {
          try { await api.releaseVram(); onNotify('info', '已释放视觉模型显存缓存'); } catch (err) { onNotify('error', String(err)); }
        }}
      />

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 lg:grid-cols-[210px_1fr_340px]">
        <Card className="overflow-y-auto p-2">
          <div className="mb-2 px-2 text-xs font-semibold text-[var(--ink-muted)]">页面（{st.pages.length}）</div>
          <div className="space-y-1">
            {st.pages.map((p, idx) => {
              const openIssues = openIssueCountByPage.get(p.id) ?? 0;
              return (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => st.setActivePageIdx(idx)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    void api.revealBookSource(activeBook.id, p.id).catch((err) => onNotify('error', String(err)));
                  }}
                  title="左键切页；右键打开原图所在文件夹"
                  className={cn(
                    'flex w-full items-center justify-between gap-1 rounded-lg px-2 py-1.5 text-left text-xs cursor-pointer',
                    idx === st.activePageIdx ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'hover:bg-[var(--surface-muted)]',
                  )}
                >
                  <span className="flex items-center gap-1 truncate">
                    {p.page_locked && <Lock className="h-3 w-3 shrink-0 text-amber-600" />}
                    第 {p.page_index + 1} 页
                  </span>
                  <div className="flex items-center gap-1">
                    {openIssues > 0 && <Badge tone="danger">{openIssues}</Badge>}
                    <Badge tone={p.status === 'done' ? 'success' : p.status === 'failed' ? 'danger' : 'neutral'}>{p.status}</Badge>
                  </div>
                </button>
              );
            })}
          </div>
        </Card>

        <WorkbenchCanvas
          key={st.activePage?.id} activePage={st.activePage}
          regions={st.regions}
          pageIssues={pageIssues}
          fonts={st.fonts}
          viewMode={st.viewMode}
          toolMode={st.toolMode}
          selectedRegionIds={st.selectedRegionIds}
          focusedIssueId={st.focusedIssueId}
          focusPoint={st.focusPoint}
          running={st.blocked}
          onViewModeChange={st.setViewMode}
          onSelectRegions={(ids) => {
            st.setSelectedRegionIds(ids);
            if (ids.length === 1 && st.rightTab === 'issues') st.setRightTab('inspector');
          }}
          onCommitRegionBox={(id, [x, y, w, h]) => {
            const r = st.regions.find((item) => item.id === id);
            if (r) void st.handleUpdateRegion({ ...r, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h, manual_edited: true });
          }}
          onCreateRegionBox={(box) => void st.handleCreateRegionBox(box)}
          onPinIssueAt={(posX, posY, regionId) => {
            st.setPendingIssuePin({ posX, posY, regionId });
            st.setRightTab('issues');
            onNotify('info', '已拾取画布坐标，请在右侧问题面板填写备注并确认');
          }}
          onFocusIssue={(issue) => {
            st.handleJumpToIssue(issue);
            st.setRightTab('issues');
          }}
          onRevealSource={async (pid) => {
            try { await api.revealBookSource(activeBook.id, pid); } catch (err) { onNotify('error', String(err)); }
          }}
          onReInpaintMissingPage={(pid) => {
            void st.runPipeline(() => api.runPagePipeline(activeBook.id, pid, st.templateId || undefined, st.providerId || undefined, 'inpaint'));
          }}
          onMergeSelected={() => void st.handleMergeSelected()}
          onReInpaintRegion={(rid) => void handleReInpaintRegion(rid)}
          onRetranslateRegion={(rid) => void handleRetranslateRegion(rid)}
          onSmartBreakRegion={(rid) => void st.handleSmartBreak(rid)}
          onToggleRegionLock={(r, field) => void st.handleUpdateRegion({ ...r, [field]: !r[field] })}
          onDeleteRegions={(ids) => void st.handleDeleteRegions(ids)}
        />

        <Card className="flex flex-col overflow-hidden">
          <div className="flex items-center gap-1 border-b border-[var(--border)] px-2 py-1.5">
            {([
              ['inspector', '精修属性'],
              ['list', `气泡 (${st.regions.length})`],
              ['issues', `问题 (${st.issues.filter((i) => i.state === 'open').length})`],
            ] as const).map(([key, label]) => (
              <Button key={key} size="sm" variant={st.rightTab === key ? 'primary' : 'ghost'} onClick={() => st.setRightTab(key)}>
                {label}
              </Button>
            ))}
          </div>

          {st.rightTab === 'inspector' && (
            <RegionInspector
              regions={st.regions}
              selectedIds={st.selectedRegionIds}
              fonts={st.fonts}
              pageLocked={st.activePage?.page_locked ?? false}
              running={st.blocked}
              busyRegionId={st.busyRegionId}
              onUpdateRegion={(next) => void st.handleUpdateRegion(next)}
              onSmartBreak={(rid) => void st.handleSmartBreak(rid, false)}
              onStripBreaks={(rid) => void st.handleSmartBreak(rid, true)}
              onReInpaint={(rid, engine) => void handleReInpaintRegion(rid, engine)}
              onRetranslate={(rid) => void handleRetranslateRegion(rid)}
              hasHttpInpaint={hasHttpInpaint}
              onMergeSelected={() => void st.handleMergeSelected()}
              onDeleteSelected={() => void st.handleDeleteRegions(st.selectedRegionIds)}
            />
          )}

          {st.rightTab === 'list' && (
            <RegionListPanel
              regions={st.regions}
              selectedIds={st.selectedRegionIds}
              pageLocked={(st.activePage?.page_locked ?? false) || st.blocked}
              busyRegionId={st.busyRegionId}
              onSelectRegions={st.setSelectedRegionIds}
              onMergeSelected={() => void st.handleMergeSelected()}
              onDeleteSelected={() => void st.handleDeleteRegions(st.selectedRegionIds)}
              onReInpaint={(rid) => void handleReInpaintRegion(rid)}
              onRetranslate={(rid) => void handleRetranslateRegion(rid)}
            />
          )}

          {st.rightTab === 'issues' && (
            <IssueMarkersPanel
              issues={st.issues}
              pages={st.pages}
              activePageId={st.activePage?.id ?? null}
              focusedIssueId={st.focusedIssueId}
              pendingPin={st.pendingIssuePin}
              onCancelPin={() => st.setPendingIssuePin(null)}
              onCreateIssue={(input) => void st.handleCreateIssue(input)}
              onUpdateIssue={(id, kind, note, state) => void st.handleUpdateIssue(id, kind, note, state)}
              onDeleteIssue={(id) => void st.handleDeleteIssue(id)}
              onJumpToIssue={st.handleJumpToIssue}
            />
          )}
        </Card>
      </div>

      <GlossaryModal
        open={glossaryOpen}
        bookId={activeBook.id}
        providerId={st.providerId || undefined}
        onClose={() => setGlossaryOpen(false)}
        onNotify={onNotify}
      />

      <ExportBookModal
        open={exportOpen}
        book={activeBook}
        onClose={() => setExportOpen(false)}
        onNotify={onNotify}
      />
    </div>
  );
}
