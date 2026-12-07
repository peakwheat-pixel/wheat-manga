import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { usePageHistory } from '@/components/workbench/usePageHistory';
import { useWorkbenchIssues } from '@/components/workbench/useWorkbenchIssues';
import { useRegionEdits } from './useRegionEdits';
import { currentActivity, setActivity, useActivity } from '@/lib/workbenchActivity';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { api } from '@/lib/tauri';
import type {
  BrushStrokePoint, ChapterSummary, FontItem, PageItem, PipelineMode, PipelineProgressEvent,
  PromptTemplateItem, ProviderConfig, RegionItem, WorkbenchToolMode,
} from '@/lib/types';

export interface PipelineProgressState {
  current: number;
  total: number;
  percent: number;
  stage: string;
}

export function useWorkbenchState(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [chapters, setChapters] = useState<ChapterSummary[]>([]);
  const [loaded, setLoaded] = useState<{ id: string; rows: RegionItem[] } | null>(null);
  const [liveRegionOverride, setLiveRegionOverride] = useState<RegionItem | null>(null);
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [templates, setTemplates] = useState<PromptTemplateItem[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [templateId, setTemplateId] = useState('');
  const [providerId, setProviderId] = useState('');
  const [pipelineMode, setPipelineMode] = useState<PipelineMode>('full');
  const [pageRangeText, setPageRangeText] = useState('');
  const [brushRadiusNorm, setBrushRadiusNorm] = useState(0.025);
  const [activePageIdx, changePage] = useState(0);
  const [viewMode, setViewMode] = useState<'raw' | 'clean'>('clean');
  const [toolMode, setToolMode] = useState<WorkbenchToolMode>('select');
  const [rightTab, setRightTab] = useState<'inspector' | 'list' | 'issues'>('inspector');
  const [selectedRegionIds, setSelectedRegionIds] = useState<string[]>([]);
  const activity = useActivity();
  const running = activity === 'pipeline';
  const [retry, setRetry] = useState(0);
  const [progressText, setProgressText] = useState<string | null>(null);
  const [pipelineProgress, setPipelineProgress] = useState<PipelineProgressState | null>(null);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);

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
    selectedBookId, activePage, pages, setActivePageIdx, setSelectedRegionIds, setToolMode, onNotify,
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
    Promise.all([api.listPromptTemplates(), api.listProviders(), api.getSettingsMap(), api.listFonts()])
      .then(([ts, ps, settings, fontList]) => {
        setTemplates(ts);
        setProviders(ps);
        setFonts(fontList);
        fontList.filter((f) => f.source === 'custom').slice(0, 12).forEach((f) => {
          void ensureCustomFontLoaded(f).catch(() => undefined);
        });
        if (ts[0]) setTemplateId(ts[0].id);
        const activeId = String(settings['translation.active_provider_id'] ?? '');
        const matched = ps.find((p) => p.provider_id === activeId) ?? ps[0];
        if (matched) setProviderId(matched.provider_id);
      })
      .catch((err) => onNotify('error', String(err)));
  }, [onNotify]);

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
    select: setSelectedRegionIds, setToolMode, notify: onNotify, refreshIssues,
    inspect: () => setRightTab('inspector'),
    escape: () => { setToolMode('select'); issueCtrl.setPendingIssuePin(null); },
    publish: (id, rows) => { if (activePageIdRef.current === id) setLoaded({ id, rows }); },
    reload: async () => {
      if (selectedBookId) await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      await refreshIssues();
    },
  });

  useEffect(() => {
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      setProgressText(ev.payload.message);
      const isEnd = ev.payload.stage === 'finished' || ev.payload.stage === 'canceled';
      const total = Math.max(0, ev.payload.total_pages);
      const current = Math.max(0, Math.min(ev.payload.page_index, total));
      const percent = total > 0 ? Math.min(100, Math.round((current / total) * 100)) : 0;
      setPipelineProgress(isEnd ? null : { current, total, percent, stage: ev.payload.stage });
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
  }, [selectedBookId, activePage?.id, loadBookPages, loadRegions, history.clearAll]);

  const runPipeline = async (fn: () => Promise<{ succeeded: number; failed: number; skipped: number }>) => {
    if (!selectedBookId || currentActivity()) return;
    await flushInspector();
    setActivity('pipeline');
    try {
      const res = await fn();
      history.clearAll();
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `流水线结束：成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页`);
    } catch (err) { onNotify('error', String(err)); } finally { setActivity(null); setPipelineProgress(null); }
  };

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

  const handleTogglePageLock = async () => {
    if (!activePage) return;
    if (currentActivity()) { onNotify('info', '正在保存上一步修改，请稍后重试'); return; }
    try {
      const updated = await api.setPageLocked(activePage.id, !activePage.page_locked);
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
      onNotify('info', updated.page_locked ? '已锁定当前页，防止误修改' : '已解除当前页锁定');
    } catch (err) { onNotify('error', String(err)); }
  };

  const handleCommitBrushStroke = async (points: BrushStrokePoint[], radiusNorm: number) => {
    if (!activePage || currentActivity() || activePage.page_locked) return;
    setActivity('region');
    try {
      const updated = toolMode === 'inpaint_brush'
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
    pages, chapters, regions, displayRegions, fonts, templates, providers, templateId, providerId,
    pipelineMode, pageRangeText, brushRadiusNorm, activePageIdx, activePage, viewMode, toolMode,
    rightTab, selectedRegionIds, running, progressText, pipelineProgress, busyRegionId,
    blocked: !ready || !!activity, canUndo: history.canUndo(activePage?.id ?? null),
    canRedo: history.canRedo(activePage?.id ?? null), clearPageHistory: history.clearHistory,
    pushPageHistory: history.pushHistory, setLiveRegionOverride, registerInspectorFlush, flushInspector,
    focusRegion, stepPage, stepRegion, setTemplateId, setProviderId, setPipelineMode,
    setPageRangeText, setBrushRadiusNorm, setActivePageIdx, setViewMode, setToolMode, setRightTab,
    setSelectedRegionIds, setBusyRegionId, loadBookPages, loadRegions, runPipeline, ...edits,
    handleTogglePageLock, handleCommitBrushStroke, ...issueCtrl,
  };
}
