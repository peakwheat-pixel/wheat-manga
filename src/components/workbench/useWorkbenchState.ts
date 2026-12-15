import { useDesktopDraft } from '@/lib/desktop';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { usePageHistory } from '@/components/workbench/usePageHistory';
import { usePipelineProgress, usePipelineProgressFeed } from '@/components/workbench/usePipelineProgress';
import { useRegionEdits } from '@/components/workbench/useRegionEdits';
import { useVramStatus } from '@/components/workbench/useVramStatus';
import { useWorkbenchConfig } from '@/components/workbench/useWorkbenchConfig';
import { useWorkbenchIssues } from '@/components/workbench/useWorkbenchIssues';
import { api } from '@/lib/tauri';
import { currentActivity, setActivity, useActivity, whenIdle } from '@/lib/workbenchActivity';
import type { PageSnapshot } from '@/components/workbench/regionJob';
import type { BrushStrokePoint, ChapterSummary, PageItem, PipelineMode, RegionItem } from '@/lib/types';

export function useWorkbenchState(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const cfg = useWorkbenchConfig(onNotify);
  const [pages, setPages] = useState<PageItem[]>([]);
  const [chapters, setChapters] = useState<ChapterSummary[]>([]);
  const [loaded, setLoaded] = useState<{ id: string; rows: RegionItem[] } | null>(null);
  const [liveRegionOverride, setLiveRegionOverride] = useState<RegionItem | null>(null);
  const [activePageIdx, changePage] = useState(0);
  const [rightTab, setRightTab] = useState<'inspector' | 'list' | 'issues'>('inspector');
  const [selectedRegionIds, setSelectedRegionIds] = useState<string[]>([]);
  const activity = useActivity();
  const running = activity === 'pipeline';
  const [retry, setRetry] = useState(0);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);
  const { vramStatus, refreshVramStatus } = useVramStatus();
  const progressCtrl = usePipelineProgress();

  const lastReloadAtRef = useRef(0);
  // 流水线开始时当前页的样子；结束时作为一步入栈，之后可以把当前页撤销回流水线之前
  const pipelineStartRef = useRef<PageSnapshot | null>(null);
  const pagesSeq = useRef(0);
  const activePageIdRef = useRef<string | null>(null);
  const regionsReqSeqRef = useRef(0);
  const flushInspectorRef = useRef<(() => Promise<void>) | null>(null);
  const focusSeqRef = useRef(1);
  const autoSelectFirstRef = useRef(false);
  const history = usePageHistory();
  const activePage = pages[activePageIdx] ?? null;
  activePageIdRef.current = activePage?.id ?? null;

  const registerInspectorFlush = useCallback((fn: (() => Promise<void>) | null) => {
    flushInspectorRef.current = fn;
  }, []);

  const flushInspector = useCallback(async () => { await flushInspectorRef.current?.(); }, []);
  useDesktopDraft(flushInspector);

  const setActivePageIdx = useCallback((idx: number) => {
    void (async () => {
      await flushInspectorRef.current?.();
      // 保存或单框任务进行中：等它结束再翻页，不丢弃这次操作（流水线运行中照常可以翻页）
      if (currentActivity() === 'saving' || currentActivity() === 'region') await whenIdle();
      setLiveRegionOverride(null);
      changePage(idx);
      setRetry((n) => n + 1);
    })();
  }, []);

  const issueCtrl = useWorkbenchIssues(
    selectedBookId, activePage, pages, setActivePageIdx, setSelectedRegionIds, cfg.setToolMode, onNotify,
  );
  const setFocusPoint = issueCtrl.setFocusPoint;

  const loadBookPages = useCallback(async (bid: string) => {
    const seq = ++pagesSeq.current;
    try {
      const [list, chs] = await Promise.all([api.listBookPages(bid), api.listBookChapters(bid)]);
      if (seq === pagesSeq.current) {
        setPages(list);
        setChapters(chs);
      }
    } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

  const loadRegions = useCallback(async (pid: string) => {
    if (activePageIdRef.current !== pid) return;
    setLoaded(null);
    const seq = ++regionsReqSeqRef.current;
    try {
      const list = await api.listPageRegions(pid);
      if (activePageIdRef.current === pid && regionsReqSeqRef.current === seq) {
        setLoaded({ id: pid, rows: list });
        if (autoSelectFirstRef.current) {
          autoSelectFirstRef.current = false;
          if (list[0]) {
            const first = list[0];
            setSelectedRegionIds([first.id]);
            setRightTab('inspector');
            setFocusPoint({ pageId: first.page_id, x: first.bbox_x + first.bbox_w / 2, y: first.bbox_y + first.bbox_h / 2, seq: ++focusSeqRef.current });
          }
        }
      }
    } catch (err) {
      if (activePageIdRef.current === pid) onNotify('error', String(err));
    }
  }, [onNotify, setFocusPoint]);

  useEffect(() => {
    history.clearAll();
    setLiveRegionOverride(null);
    if (!selectedBookId) {
      setPages([]);
      issueCtrl.resetIssuesState();
      return;
    }
    changePage(0);
    setSelectedRegionIds([]);
    issueCtrl.resetIssuesState();
    void loadBookPages(selectedBookId);
  }, [selectedBookId, loadBookPages, issueCtrl.loadIssues]);

  useEffect(() => {
    setSelectedRegionIds([]);
    setLiveRegionOverride(null);
    issueCtrl.setPendingIssuePin(null);
    if (!activePage) {
      setLoaded(null);
      return;
    }
    void loadRegions(activePage.id);
    if (selectedBookId) void issueCtrl.loadIssues(selectedBookId);
  }, [activePage?.id, loadRegions, retry, selectedBookId, issueCtrl.loadIssues]);

  const ready = !!activePage && loaded?.id === activePage.id && issueCtrl.issuesLoaded;
  const regions = ready ? loaded.rows : [];
  const displayRegions = useMemo(() => {
    if (!liveRegionOverride) return regions;
    return regions.map((r) => (r.id === liveRegionOverride.id ? liveRegionOverride : r));
  }, [regions, liveRegionOverride]);

  const refreshIssues = async () => { if (selectedBookId) await issueCtrl.loadIssues(selectedBookId); };
  const edits = useRegionEdits({
    page: activePage, ready, regions, issues: issueCtrl.issues, history, selected: selectedRegionIds,
    select: setSelectedRegionIds, setToolMode: cfg.setToolMode, notify: onNotify, refreshIssues,
    inspect: () => setRightTab('inspector'),
    escape: () => { cfg.setToolMode('select'); issueCtrl.setPendingIssuePin(null); },
    publish: (id, rows) => { if (activePageIdRef.current === id) setLoaded({ id, rows }); },
    reload: async () => {
      if (selectedBookId) await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      await refreshIssues();
    },
  });

  const progressText = usePipelineProgressFeed(
    (ev) => {
      progressCtrl.handleEvent(ev.payload);
      if (!selectedBookId || ev.payload.book_id !== selectedBookId) return;
      // 不是从本面板发起的流水线：首个事件到达时记下当前页的样子，界面还没刷新，仍是变更前的内容
      pipelineStartRef.current ??= edits.capturePageSnapshot();
      const now = Date.now();
      if (now - lastReloadAtRef.current >= 300) {
        lastReloadAtRef.current = now; void loadBookPages(selectedBookId);
      }
    },
    (ev) => {
      if (!selectedBookId || ev.payload.book_id !== selectedBookId) return;
      edits.finishBookWideChange(pipelineStartRef.current);
      pipelineStartRef.current = null;
      void loadBookPages(selectedBookId);
      if (activePage) void loadRegions(activePage.id);
    },
  );
  const runPipeline = async (
    fn: () => Promise<Pick<import('@/lib/types').PipelineRunSummary, 'succeeded'|'failed'|'skipped'|'translation'|'canceled'|'halt_reason'>>,
    modeOverride?: PipelineMode,
    totalGuess?: number,
  ) => {
    if (!selectedBookId || currentActivity() || cfg.savingMode) return;
    await flushInspector();
    pipelineStartRef.current = edits.capturePageSnapshot();
    progressCtrl.beginRun(modeOverride ?? cfg.pipelineMode, totalGuess ?? pages.length);
    setActivity('pipeline');
    try {
      const res = await fn();
      edits.finishBookWideChange(pipelineStartRef.current);
      pipelineStartRef.current = null;
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      const t = res.translation;
      const details = t ? [t.mode, t.batches + ' 批', t.requests + ' 次请求', '已校对 ' + t.reviewed + ' 框',
        '待校对 ' + t.review_pending + ' 框', '跳过锁定 ' + t.locked + ' 框'].filter(Boolean).join(' · ') : '';
      onNotify(res.failed || res.halt_reason ? 'error' : 'info', `${res.halt_reason ? `${res.halt_reason}（` : res.canceled ? '已取消，' : ''}成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页${res.halt_reason ? '）' : '。'}${details}`);
    } catch (err) { onNotify('error', String(err)); } finally {
      setActivity(null);
      progressCtrl.markStopped();
      void refreshVramStatus();
    }
  };

  const handleApplyTypesetSettings = async (scope: 'page' | 'book', overrideManual: boolean) => {
    if (!selectedBookId || currentActivity()) return;
    if (scope === 'page' && !activePage) return;
    await flushInspector();
    const before = edits.capturePageSnapshot();
    setActivity('saving');
    try {
      const count = await api.applyTypesetSettings({
        book_id: selectedBookId,
        page_id: scope === 'page' ? activePage!.id : null,
        override_manual: overrideManual,
      });
      // 应用到整卷会改写全书页面的版本号（其他页的历史作废）；只应用到本页时其他页不受影响
      if (count > 0 && scope === 'book') edits.finishBookWideChange(before);
      else if (count > 0) edits.pushExternalHistory(before, 'external');
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `已将当前排版设置应用到 ${count} 个未锁定气泡`);
    } catch (err) { onNotify('error', String(err)); } finally { setActivity(null); }
  };

  const jumpToPageId = useCallback((pageId: string) => {
    const idx = pages.findIndex((p) => p.id === pageId);
    if (idx >= 0) setActivePageIdx(idx);
  }, [pages, setActivePageIdx]);

  const wasRunning = useRef(running || activity === 'region');
  useEffect(() => {
    if (wasRunning.current && !activity && selectedBookId) {
      void loadBookPages(selectedBookId);
      if (activePage) void loadRegions(activePage.id);
    }
    wasRunning.current = running || activity === 'region';
  }, [activity, running, selectedBookId, activePage?.id, loadBookPages, loadRegions]);
  const togglePageLockFor = async (page: PageItem) => {
    if (currentActivity()) { onNotify('info', '正在保存上一步修改，请稍后重试'); return; }
    try {
      const updated = await api.setPageLocked(page.id, !page.page_locked);
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
      onNotify('info', updated.page_locked ? `已锁定第 ${updated.page_index + 1} 页` : `已解锁第 ${updated.page_index + 1} 页`);
    } catch (err) { onNotify('error', String(err)); }
  };
  const handleTogglePageLock = () => (activePage ? togglePageLockFor(activePage) : Promise.resolve());
  const handleCommitBrushStroke = async (points: BrushStrokePoint[], radiusNorm: number) => {
    if (!activePage || currentActivity() || activePage.page_locked) return;
    setActivity('region');
    const before = edits.capturePageSnapshot();
    try {
      const updated = cfg.toolMode === 'inpaint_brush'
        ? await api.inpaintCleanBrush(activePage.id, points, radiusNorm)
        : await api.restoreCleanBrush(activePage.id, points, radiusNorm);
      // 底图的修改改不回去，但这一步要入栈：此前的精修不会因为用了一次笔刷就失去撤销
      edits.pushExternalHistory(before, 'pixels');
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
    } catch (err) { onNotify('error', String(err)); } finally { setActivity(null); }
  };

  const focusRegion = useCallback((r: RegionItem) => {
    setSelectedRegionIds([r.id]);
    setFocusPoint({ pageId: r.page_id, x: r.bbox_x + r.bbox_w / 2, y: r.bbox_y + r.bbox_h / 2, seq: ++focusSeqRef.current });
  }, [setFocusPoint]);

  const stepPage = useCallback((delta: -1 | 1) => {
    if (pages.length === 0) return;
    const target = Math.max(0, Math.min(pages.length - 1, activePageIdx + delta));
    if (target !== activePageIdx) setActivePageIdx(target);
  }, [pages.length, activePageIdx, setActivePageIdx]);

  const stepRegion = useCallback(async (delta: -1 | 1, crossPageOnEnd = false) => {
    await flushInspector();
    // 保存或单框任务进行中：等它结束再跳气泡，不丢弃这次 Tab / Alt+方向键（与 NM-055 翻页一致）
    if (currentActivity() === 'saving' || currentActivity() === 'region') await whenIdle();
    if (regions.length === 0) {
      if (crossPageOnEnd && delta > 0 && activePageIdx < pages.length - 1) {
        autoSelectFirstRef.current = true;
        setActivePageIdx(activePageIdx + 1);
      }
      return;
    }
    const curIdx = selectedRegionIds.length > 0 ? regions.findIndex((r) => r.id === selectedRegionIds[0]) : -1;
    if (crossPageOnEnd && delta > 0 && curIdx === regions.length - 1 && activePageIdx < pages.length - 1) {
      autoSelectFirstRef.current = true;
      setActivePageIdx(activePageIdx + 1);
      return;
    }
    const nextIdx = curIdx < 0 ? (delta > 0 ? 0 : regions.length - 1) : (curIdx + delta + regions.length) % regions.length;
    focusRegion(regions[nextIdx]);
  }, [flushInspector, regions, selectedRegionIds, activePageIdx, pages.length, setActivePageIdx, focusRegion]);

  return {
    ...cfg,
    pages, chapters, regions, displayRegions, activePageIdx, activePage,
    rightTab, selectedRegionIds, running, progressText,
    progressBoard: progressCtrl.board, dismissProgress: progressCtrl.dismiss,
    vramStatus, refreshVramStatus, busyRegionId,
    canQueueLayout: ready && activity === 'saving' && edits.savingRegionEdits,
    blocked: !ready || !!activity, canUndo: history.canUndo(activePage?.id ?? null),
    canRedo: history.canRedo(activePage?.id ?? null), clearPageHistory: history.clearHistory,
    pushPageHistory: history.pushHistory, setLiveRegionOverride, registerInspectorFlush, flushInspector,
    focusRegion, stepPage, stepRegion, setActivePageIdx, jumpToPageId, setRightTab,
    setSelectedRegionIds, setBusyRegionId, loadBookPages, loadRegions, runPipeline,
    handleApplyTypesetSettings, ...edits,
    handleTogglePageLock, togglePageLockFor, handleCommitBrushStroke, ...issueCtrl,
  };
}
