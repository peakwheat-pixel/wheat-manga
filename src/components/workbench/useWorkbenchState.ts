import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { usePageHistory } from '@/components/workbench/usePageHistory';
import { usePipelineProgress } from '@/components/workbench/usePipelineProgress';
import { useRegionEdits } from '@/components/workbench/useRegionEdits';
import { useWorkbenchConfig } from '@/components/workbench/useWorkbenchConfig';
import { useWorkbenchIssues } from '@/components/workbench/useWorkbenchIssues';
import { api } from '@/lib/tauri';
import { currentActivity, setActivity, useActivity } from '@/lib/workbenchActivity';
import type { BrushStrokePoint, ChapterSummary, PageItem, PipelineMode, PipelineProgressEvent, RegionItem, VramResidencyStatus } from '@/lib/types';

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
  const [progressText, setProgressText] = useState<string | null>(null);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);
  const [vramStatus, setVramStatus] = useState<VramResidencyStatus | null>(null);
  const progressCtrl = usePipelineProgress();

  const lastReloadAtRef = useRef(0);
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

  const flushInspector = useCallback(async () => {
    await flushInspectorRef.current?.();
  }, []);

  const setActivePageIdx = useCallback((idx: number) => {
    void (async () => {
      await flushInspectorRef.current?.();
      if (currentActivity() === 'saving' || currentActivity() === 'region') return;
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

  const refreshVramStatus = useCallback(async () => {
    try { setVramStatus(await api.getVramStatus()); } catch { /* 忽略轮询错误 */ }
  }, []);

  useEffect(() => {
    void refreshVramStatus();
    const id = window.setInterval(() => { void refreshVramStatus(); }, 15000);
    return () => window.clearInterval(id);
  }, [refreshVramStatus]);

  useEffect(() => {
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      setProgressText(ev.payload.message);
      progressCtrl.handleEvent(ev.payload);
      const isEnd = ev.payload.stage === 'finished' || ev.payload.stage === 'canceled';
      if (selectedBookId && ev.payload.book_id === selectedBookId) {
        const now = Date.now();
        if (isEnd || now - lastReloadAtRef.current >= 300) {
          lastReloadAtRef.current = now;
          void loadBookPages(selectedBookId);
          if (isEnd) {
            history.clearAll();
            if (activePage) void loadRegions(activePage.id);
          }
        }
      }
    });
    return () => { void unlistenPromise.then((u) => u()); };
  }, [selectedBookId, activePage?.id, loadBookPages, loadRegions, history.clearAll, progressCtrl.handleEvent]);

  const runPipeline = async (
    fn: () => Promise<{ succeeded: number; failed: number; skipped: number }>,
    modeOverride?: PipelineMode,
    totalGuess?: number,
  ) => {
    if (!selectedBookId || currentActivity()) return;
    await flushInspector();
    progressCtrl.beginRun(modeOverride ?? cfg.pipelineMode, totalGuess ?? pages.length);
    setActivity('pipeline');
    try {
      const res = await fn();
      history.clearAll();
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `流水线结束：成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页`);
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
    setActivity('saving');
    try {
      const count = await api.applyTypesetSettings({
        book_id: selectedBookId,
        page_id: scope === 'page' ? activePage!.id : null,
        override_manual: overrideManual,
      });
      history.clearAll();
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `已将当前排版设置应用到 ${count} 个未锁定气泡`);
    } catch (err) { onNotify('error', String(err)); } finally { setActivity(null); }
  };

  const jumpToPageId = useCallback((pageId: string) => {
    const idx = pages.findIndex((p) => p.id === pageId);
    if (idx >= 0) setActivePageIdx(idx);
  }, [pages, setActivePageIdx]);

  const wasPipeline = useRef(running);
  const wasRunning = useRef(running || activity === 'region');
  useEffect(() => {
    if (wasRunning.current && !activity && selectedBookId) {
      if (wasPipeline.current) history.clearAll();
      void loadBookPages(selectedBookId);
      if (activePage) void loadRegions(activePage.id);
    }
    wasPipeline.current = running;
    wasRunning.current = running || activity === 'region';
  }, [activity, running, selectedBookId, activePage?.id, history.clearAll, loadBookPages, loadRegions]);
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
    try {
      const updated = cfg.toolMode === 'inpaint_brush'
        ? await api.inpaintCleanBrush(activePage.id, points, radiusNorm)
        : await api.restoreCleanBrush(activePage.id, points, radiusNorm);
      history.clearHistory(activePage.id);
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
    if (currentActivity() === 'saving' || currentActivity() === 'region') return;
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
    blocked: !ready || !!activity, canUndo: history.canUndo(activePage?.id ?? null),
    canRedo: history.canRedo(activePage?.id ?? null), clearPageHistory: history.clearHistory,
    pushPageHistory: history.pushHistory, setLiveRegionOverride, registerInspectorFlush, flushInspector,
    focusRegion, stepPage, stepRegion, setActivePageIdx, jumpToPageId, setRightTab,
    setSelectedRegionIds, setBusyRegionId, loadBookPages, loadRegions, runPipeline,
    handleApplyTypesetSettings, ...edits,
    handleTogglePageLock, togglePageLockFor, handleCommitBrushStroke, ...issueCtrl,
  };
}
