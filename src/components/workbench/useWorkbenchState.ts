import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { usePageHistory } from '@/components/workbench/usePageHistory';
import { estimateMaxCharsPerLine, smartBreakCjkText, stripManualLineBreaks } from '@/lib/cjkLineBreak';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { api } from '@/lib/tauri';
import type {
  FontItem, IssueKind, IssueMarkerItem, PageItem, PipelineProgressEvent,
  PromptTemplateItem, ProviderConfig, RegionItem, WorkbenchToolMode,
} from '@/lib/types';

export function useWorkbenchState(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [regions, setRegions] = useState<RegionItem[]>([]);
  const [issues, setIssues] = useState<IssueMarkerItem[]>([]);
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [templates, setTemplates] = useState<PromptTemplateItem[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [templateId, setTemplateId] = useState('');
  const [providerId, setProviderId] = useState('');
  const [activePageIdx, setActivePageIdx] = useState(0);
  const [viewMode, setViewMode] = useState<'raw' | 'clean'>('clean');
  const [toolMode, setToolMode] = useState<WorkbenchToolMode>('select');
  const [rightTab, setRightTab] = useState<'inspector' | 'list' | 'issues'>('inspector');
  const [selectedRegionIds, setSelectedRegionIds] = useState<string[]>([]);
  const [focusedIssueId, setFocusedIssueId] = useState<string | null>(null);
  const [pendingIssuePin, setPendingIssuePin] = useState<{ posX: number; posY: number; regionId?: string } | null>(null);
  const [running, setRunning] = useState(false);
  const [progressText, setProgressText] = useState<string | null>(null);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);

  const lastReloadAtRef = useRef(0);
  const pendingJumpPageIdRef = useRef<string | null>(null);
  const history = usePageHistory();
  const activePage = pages[activePageIdx] ?? null;

  const loadBookPages = useCallback(async (bid: string) => {
    try {
      const next = await api.listBookPages(bid);
      setPages(next);
      if (pendingJumpPageIdRef.current) {
        const idx = next.findIndex((p) => p.id === pendingJumpPageIdRef.current);
        if (idx >= 0) setActivePageIdx(idx);
        pendingJumpPageIdRef.current = null;
      }
    } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

  const loadRegions = useCallback(async (pid: string) => {
    try { setRegions(await api.listPageRegions(pid)); } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

  const loadIssues = useCallback(async (bid: string) => {
    try { setIssues(await api.listIssueMarkers(bid)); } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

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
    if (!selectedBookId) {
      setPages([]);
      setIssues([]);
      return;
    }
    setActivePageIdx(0);
    setSelectedRegionIds([]);
    setFocusedIssueId(null);
    setPendingIssuePin(null);
    void loadBookPages(selectedBookId);
    void loadIssues(selectedBookId);
  }, [selectedBookId, loadBookPages, loadIssues]);

  useEffect(() => {
    setSelectedRegionIds([]);
    if (!activePage) {
      setRegions([]);
      return;
    }
    void loadRegions(activePage.id);
  }, [activePage?.id, loadRegions]);

  useEffect(() => {
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      setProgressText(ev.payload.message);
      if (selectedBookId && ev.payload.book_id === selectedBookId) {
        const now = Date.now();
        const isEnd = ev.payload.stage === 'finished' || ev.payload.stage === 'canceled';
        if (isEnd || now - lastReloadAtRef.current >= 300) {
          lastReloadAtRef.current = now;
          void loadBookPages(selectedBookId);
          if (isEnd && activePage) void loadRegions(activePage.id);
        }
      }
    });
    return () => { void unlistenPromise.then((u) => u()); };
  }, [selectedBookId, activePage?.id, loadBookPages, loadRegions]);

  const handleUpdateRegion = useCallback(async (next: RegionItem) => {
    if (!activePage) return;
    const prev = regions;
    history.pushHistory(activePage.id, prev);
    setRegions((cur) => cur.map((r) => (r.id === next.id ? next : r)));
    try {
      const saved = await api.updateRegion({
        id: next.id, bbox_x: next.bbox_x, bbox_y: next.bbox_y, bbox_w: next.bbox_w, bbox_h: next.bbox_h,
        in_bubble: next.in_bubble, is_sfx: next.is_sfx, source_text: next.source_text,
        translated_text: next.translated_text, font_family: next.font_family, font_size: next.font_size,
        writing_mode: next.writing_mode, text_color: next.text_color, stroke_color: next.stroke_color,
        bg_color: next.bg_color, stroke_width: next.stroke_width, rotation: next.rotation,
        line_height: next.line_height, letter_spacing: next.letter_spacing,
        text_align: (next.text_align as 'start' | 'center' | 'end') || 'center',
        inpaint_mode: (next.inpaint_mode as 'lama' | 'auto' | 'solid_fill' | 'custom') || 'lama',
        translation_locked: next.translation_locked, inpaint_locked: next.inpaint_locked,
        region_locked: next.region_locked, manual_edited: next.manual_edited,
      });
      setRegions((cur) => cur.map((r) => (r.id === saved.id ? saved : r)));
    } catch (err) {
      setRegions(prev);
      onNotify('error', String(err));
    }
  }, [activePage, regions, history, onNotify]);

  const handleCreateRegionBox = useCallback(async ([x, y, w, h]: [number, number, number, number]) => {
    if (!activePage) return;
    history.pushHistory(activePage.id, regions);
    try {
      const created = await api.createRegion({
        page_id: activePage.id, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h,
        in_bubble: true, is_sfx: false, writing_mode: h >= w ? 'vertical' : 'horizontal',
        source_text: '', translated_text: '',
      });
      setRegions((cur) => [...cur, created]);
      setSelectedRegionIds([created.id]);
      setToolMode('select');
      setRightTab('inspector');
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, regions, history, onNotify]);

  const handleDeleteRegions = useCallback(async (ids: string[]) => {
    if (!activePage || ids.length === 0) return;
    const prev = regions;
    history.pushHistory(activePage.id, prev);
    try {
      const next = await api.deleteRegions(activePage.id, ids);
      setRegions(next);
      setSelectedRegionIds((cur) => cur.filter((id) => !ids.includes(id)));
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, regions, history, onNotify]);

  const handleMergeSelected = useCallback(async () => {
    if (!activePage || selectedRegionIds.length < 2) return;
    history.pushHistory(activePage.id, regions);
    try {
      const next = await api.mergeRegions({ page_id: activePage.id, region_ids: selectedRegionIds });
      setRegions(next);
      const keep = selectedRegionIds[0];
      setSelectedRegionIds(next.some((r) => r.id === keep) ? [keep] : next[0] ? [next[0].id] : []);
      onNotify('info', '已合并所选气泡框');
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, selectedRegionIds, regions, history, onNotify]);

  const handleSmartBreak = useCallback(async (regionId: string, stripOnly = false) => {
    const target = regions.find((r) => r.id === regionId);
    if (!target || !activePage) return;
    const w = activePage.width || 800;
    const h = activePage.height || 1200;
    const nextText = stripOnly
      ? stripManualLineBreaks(target.translated_text)
      : smartBreakCjkText(target.translated_text, estimateMaxCharsPerLine(target, w, h));
    if (nextText === target.translated_text) return;
    await handleUpdateRegion({ ...target, translated_text: nextText, manual_edited: true });
  }, [regions, activePage, handleUpdateRegion]);

  const handleUndoRedo = useCallback(async (dir: 'undo' | 'redo') => {
    if (!activePage || activePage.page_locked) return;
    const snap = dir === 'undo'
      ? history.popUndo(activePage.id, regions)
      : history.popRedo(activePage.id, regions);
    if (!snap) return;
    try {
      const synced = await api.syncPageRegionsSnapshot(activePage.id, snap);
      setRegions(synced);
      setSelectedRegionIds((cur) => cur.filter((id) => synced.some((r) => r.id === id)));
      onNotify('info', dir === 'undo' ? '已撤销（Ctrl+Z）' : '已重做（Ctrl+Y）');
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, regions, history, onNotify]);

  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      const el = ev.target as HTMLElement | null;
      const editingText = Boolean(el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable));
      if (ev.key === 'Escape') {
        setToolMode('select');
        setPendingIssuePin(null);
        return;
      }
      if (editingText) return;
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'z') {
        ev.preventDefault();
        void handleUndoRedo(ev.shiftKey ? 'redo' : 'undo');
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'y') {
        ev.preventDefault();
        void handleUndoRedo('redo');
      } else if ((ev.key === 'Delete' || ev.key === 'Backspace') && selectedRegionIds.length > 0 && !activePage?.page_locked) {
        ev.preventDefault();
        void handleDeleteRegions(selectedRegionIds);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleUndoRedo, handleDeleteRegions, selectedRegionIds, activePage?.page_locked]);

  const runPipeline = async (fn: () => Promise<{ succeeded: number; failed: number; skipped: number }>) => {
    if (!selectedBookId) return;
    setRunning(true);
    try {
      const res = await fn();
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `流水线结束：成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页`);
    } catch (err) { onNotify('error', String(err)); } finally { setRunning(false); }
  };

  const handleTogglePageLock = async () => {
    if (!activePage) return;
    try {
      const updated = await api.setPageLocked(activePage.id, !activePage.page_locked);
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
      onNotify('info', updated.page_locked ? '已锁定当前页，防止误修改' : '已解除当前页锁定');
    } catch (err) { onNotify('error', String(err)); }
  };

  const handleCreateIssue = async (input: { kind: IssueKind; note: string; posX: number | null; posY: number | null; regionId?: string | null }) => {
    if (!selectedBookId || !activePage) return;
    try {
      const created = await api.createIssueMarker({
        book_id: selectedBookId, page_id: activePage.id, region_id: input.regionId ?? null,
        pos_x: input.posX, pos_y: input.posY, kind: input.kind, note: input.note,
      });
      setIssues((cur) => [created, ...cur]);
      setPendingIssuePin(null);
      setFocusedIssueId(created.id);
      setToolMode('select');
    } catch (err) { onNotify('error', String(err)); }
  };

  const handleUpdateIssue = async (id: string, kind: IssueKind, note: string, state: 'open' | 'resolved') => {
    try {
      const saved = await api.updateIssueMarker({ id, kind, note, state });
      setIssues((cur) => cur.map((m) => (m.id === saved.id ? saved : m)));
    } catch (err) { onNotify('error', String(err)); }
  };

  const handleDeleteIssue = async (id: string) => {
    try {
      await api.deleteIssueMarker(id);
      setIssues((cur) => cur.filter((m) => m.id !== id));
      if (focusedIssueId === id) setFocusedIssueId(null);
    } catch (err) { onNotify('error', String(err)); }
  };

  const handleJumpToIssue = (issue: IssueMarkerItem) => {
    const idx = pages.findIndex((p) => p.id === issue.page_id);
    if (idx >= 0) setActivePageIdx(idx);
    setFocusedIssueId(issue.id);
    if (issue.region_id) setSelectedRegionIds([issue.region_id]);
  };

  return {
    pages, regions, issues, fonts, templates, providers, templateId, providerId,
    activePageIdx, activePage, viewMode, toolMode, rightTab, selectedRegionIds,
    focusedIssueId, pendingIssuePin, running, progressText, busyRegionId,
    canUndo: history.canUndo(activePage?.id ?? null),
    canRedo: history.canRedo(activePage?.id ?? null),
    setTemplateId, setProviderId, setActivePageIdx, setViewMode, setToolMode,
    setRightTab, setSelectedRegionIds, setPendingIssuePin, setBusyRegionId,
    loadBookPages, loadRegions, runPipeline, handleUpdateRegion, handleCreateRegionBox,
    handleDeleteRegions, handleMergeSelected, handleSmartBreak, handleUndoRedo,
    handleTogglePageLock, handleCreateIssue, handleUpdateIssue, handleDeleteIssue, handleJumpToIssue,
  };
}
