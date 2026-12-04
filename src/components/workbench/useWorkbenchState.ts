import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { usePageHistory } from '@/components/workbench/usePageHistory';
import { useWorkbenchIssues } from '@/components/workbench/useWorkbenchIssues';
import { estimateMaxCharsPerLine, smartBreakCjkText, stripManualLineBreaks } from '@/lib/cjkLineBreak';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { api } from '@/lib/tauri';
import type {
  FontItem, PageItem, PipelineProgressEvent, PromptTemplateItem,
  ProviderConfig, RegionItem, WorkbenchToolMode,
} from '@/lib/types';

export function useWorkbenchState(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [regions, setRegions] = useState<RegionItem[]>([]);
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
  const [running, setRunning] = useState(false);
  const [progressText, setProgressText] = useState<string | null>(null);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);

  const lastReloadAtRef = useRef(0);
  const historyBusyRef = useRef(false);
  const activePageIdRef = useRef<string | null>(null);
  const regionsReqSeqRef = useRef(0);
  const history = usePageHistory();
  const activePage = pages[activePageIdx] ?? null;
  activePageIdRef.current = activePage?.id ?? null;

  const issueCtrl = useWorkbenchIssues(
    selectedBookId, activePage, pages, setActivePageIdx, setSelectedRegionIds, setToolMode, onNotify,
  );

  const loadBookPages = useCallback(async (bid: string) => {
    try { setPages(await api.listBookPages(bid)); } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

  const loadRegions = useCallback(async (pid: string) => {
    const seq = ++regionsReqSeqRef.current;
    try {
      const list = await api.listPageRegions(pid);
      if (activePageIdRef.current === pid && regionsReqSeqRef.current === seq) {
        setRegions(list);
      }
    } catch (err) {
      if (activePageIdRef.current === pid) onNotify('error', String(err));
    }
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
    history.clearAll();
    if (!selectedBookId) {
      setPages([]);
      issueCtrl.resetIssuesState();
      return;
    }
    setActivePageIdx(0);
    setSelectedRegionIds([]);
    issueCtrl.resetIssuesState();
    void loadBookPages(selectedBookId);
    void issueCtrl.loadIssues(selectedBookId);
  }, [selectedBookId, loadBookPages, issueCtrl.loadIssues]);

  useEffect(() => {
    setSelectedRegionIds([]);
    issueCtrl.setPendingIssuePin(null);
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
          if (isEnd) {
            history.clearAll();
            if (activePage) void loadRegions(activePage.id);
          }
        }
      }
    });
    return () => { void unlistenPromise.then((u) => u()); };
  }, [selectedBookId, activePage?.id, loadBookPages, loadRegions, history.clearAll]);

  const handleUpdateRegion = useCallback(async (next: RegionItem) => {
    if (!activePage || running) return;
    const prev = regions;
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
      history.pushHistory(activePage.id, prev);
      setRegions((cur) => cur.map((r) => (r.id === saved.id ? saved : r)));
    } catch (err) {
      setRegions(prev);
      onNotify('error', String(err));
    }
  }, [activePage, running, regions, history, onNotify]);

  const handleCreateRegionBox = useCallback(async ([x, y, w, h]: [number, number, number, number]) => {
    if (!activePage || running) return;
    const prev = regions;
    try {
      const created = await api.createRegion({
        page_id: activePage.id, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h,
        in_bubble: true, is_sfx: false, writing_mode: h >= w ? 'vertical' : 'horizontal',
        source_text: '', translated_text: '',
      });
      history.pushHistory(activePage.id, prev);
      setRegions((cur) => [...cur, created]);
      setSelectedRegionIds([created.id]);
      setToolMode('select');
      setRightTab('inspector');
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, running, regions, history, onNotify]);

  const handleDeleteRegions = useCallback(async (ids: string[]) => {
    if (!activePage || running || ids.length === 0) return;
    const prev = regions;
    try {
      const next = await api.deleteRegions(activePage.id, ids);
      history.pushHistory(activePage.id, prev);
      setRegions(next);
      setSelectedRegionIds((cur) => cur.filter((id) => !ids.includes(id)));
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, running, regions, history, onNotify]);

  const handleMergeSelected = useCallback(async () => {
    if (!activePage || running || selectedRegionIds.length < 2) return;
    const prev = regions;
    try {
      const next = await api.mergeRegions({ page_id: activePage.id, region_ids: selectedRegionIds });
      history.pushHistory(activePage.id, prev);
      setRegions(next);
      const retained = next.find((r) => selectedRegionIds.includes(r.id)) ?? next[0];
      setSelectedRegionIds(retained ? [retained.id] : []);
      onNotify('info', '已合并所选气泡框');
    } catch (err) { onNotify('error', String(err)); }
  }, [activePage, running, selectedRegionIds, regions, history, onNotify]);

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
    if (!activePage || activePage.page_locked || running || historyBusyRef.current) return;
    const snap = dir === 'undo' ? history.peekUndo(activePage.id) : history.peekRedo(activePage.id);
    if (!snap) return;
    historyBusyRef.current = true;
    try {
      const synced = await api.syncPageRegionsSnapshot(activePage.id, activePage.updated_at, snap);
      if (dir === 'undo') history.commitUndo(activePage.id, regions);
      else history.commitRedo(activePage.id, regions);
      setRegions(synced);
      setSelectedRegionIds((cur) => cur.filter((id) => synced.some((r) => r.id === id)));
      onNotify('info', dir === 'undo' ? '已撤销（Ctrl+Z）' : '已重做（Ctrl+Y）');
    } catch (err) {
      const msg = String(err);
      if (msg.includes('历史已失效')) {
        history.clearHistory(activePage.id);
        void loadRegions(activePage.id);
      }
      onNotify('error', msg);
    } finally { historyBusyRef.current = false; }
  }, [activePage, running, regions, history, loadRegions, onNotify]);

  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      const el = ev.target as HTMLElement | null;
      const editingText = Boolean(el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable));
      if (ev.key === 'Escape') {
        setToolMode('select');
        issueCtrl.setPendingIssuePin(null);
        return;
      }
      if (editingText || running) return;
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'z') {
        ev.preventDefault();
        void handleUndoRedo(ev.shiftKey ? 'redo' : 'undo');
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'y') {
        ev.preventDefault();
        void handleUndoRedo('redo');
      } else if (ev.key === 'Delete' && selectedRegionIds.length > 0 && !activePage?.page_locked) {
        ev.preventDefault();
        void handleDeleteRegions(selectedRegionIds);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [handleUndoRedo, handleDeleteRegions, selectedRegionIds, activePage?.page_locked, running]);

  const runPipeline = async (fn: () => Promise<{ succeeded: number; failed: number; skipped: number }>) => {
    if (!selectedBookId) return;
    setRunning(true);
    try {
      const res = await fn();
      history.clearAll();
      await loadBookPages(selectedBookId);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `流水线结束：成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页`);
    } catch (err) { onNotify('error', String(err)); } finally { setRunning(false); }
  };

  const handleTogglePageLock = async () => {
    if (!activePage || running) return;
    try {
      const updated = await api.setPageLocked(activePage.id, !activePage.page_locked);
      setPages((cur) => cur.map((p) => (p.id === updated.id ? updated : p)));
      onNotify('info', updated.page_locked ? '已锁定当前页，防止误修改' : '已解除当前页锁定');
    } catch (err) { onNotify('error', String(err)); }
  };

  return {
    pages, regions, fonts, templates, providers, templateId, providerId,
    activePageIdx, activePage, viewMode, toolMode, rightTab, selectedRegionIds,
    running, progressText, busyRegionId,
    canUndo: history.canUndo(activePage?.id ?? null),
    canRedo: history.canRedo(activePage?.id ?? null),
    clearPageHistory: history.clearHistory,
    setTemplateId, setProviderId, setActivePageIdx, setViewMode, setToolMode,
    setRightTab, setSelectedRegionIds, setBusyRegionId,
    loadBookPages, loadRegions, runPipeline, handleUpdateRegion, handleCreateRegionBox,
    handleDeleteRegions, handleMergeSelected, handleSmartBreak, handleUndoRedo,
    handleTogglePageLock, ...issueCtrl,
  };
}
