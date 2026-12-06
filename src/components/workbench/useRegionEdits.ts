import { useEffect, useRef } from 'react';
import { estimateMaxCharsPerLine, smartBreakCjkText, stripManualLineBreaks } from '@/lib/cjkLineBreak';
import { api } from '@/lib/tauri';
import { currentActivity, setActivity } from '@/lib/workbenchActivity';
import type { IssueMarkerItem, PageItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import type { Snapshot, usePageHistory } from './usePageHistory';

interface Props {
  page: PageItem | null;
  ready: boolean;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  history: ReturnType<typeof usePageHistory>;
  selected: string[];
  select: (ids: string[]) => void;
  publish: (pageId: string, rows: RegionItem[]) => void;
  refreshIssues: () => Promise<void>;
  reload: () => Promise<void>;
  setToolMode: (mode: WorkbenchToolMode) => void;
  inspect: () => void;
  escape: () => void;
  notify: (kind: 'info' | 'error', text: string) => void;
}

export function useRegionEdits({
  page, ready, regions, issues, history, selected, select, publish, refreshIssues, reload,
  setToolMode, inspect, escape, notify,
}: Props) {
  const snapshot = (): Snapshot => ({
    regions,
    links: issues.filter((m) => m.page_id === page?.id).map(({ id, region_id }) => ({ id, region_id })),
  });

  async function edit(action: (p: PageItem, prev: Snapshot) => Promise<RegionItem[]>, structural = false, undo = false) {
    if (!page || !ready || page.page_locked) return;
    // 这些操作依赖当前页的框快照，不能排队到保存之后：被拦下时给出提示，避免看起来像没反应
    if (currentActivity()) { notify('info', '正在保存上一步修改，请稍后重试'); return; }
    const prev = snapshot();
    setActivity('saving');
    try {
      const rows = await action(page, prev);
      if (!undo) history.pushHistory(page.id, prev);
      publish(page.id, rows);
      if (structural) await refreshIssues();
    } catch (err) {
      if (undo && /历史已失效|打点已变更/.test(String(err))) {
        history.clearHistory(page.id);
        await reload();
      }
      notify('error', String(err));
    } finally {
      setActivity(null);
    }
  }

  const handleUpdateRegion = (next: RegionItem) => edit(async (p) => {
    if (next.page_id !== p.id || !regions.some((r) => r.id === next.id && r.updated_at === next.updated_at)) {
      throw new Error('气泡已变化，请在当前页重试。');
    }
    const saved = await api.updateRegion({
      ...next,
      text_align: (next.text_align as 'start' | 'center' | 'end') || 'center',
      inpaint_mode: (next.inpaint_mode as 'lama' | 'auto' | 'solid_fill' | 'custom') || 'lama',
    });
    return regions.map((r) => r.id === saved.id ? saved : r);
  });

  const handleCreateRegionBox = ([x, y, w, h]: [number, number, number, number]) => edit(async (p) => {
    const created = await api.createRegion({
      page_id: p.id, bbox_x: x, bbox_y: y, bbox_w: w, bbox_h: h,
      in_bubble: true, is_sfx: false, writing_mode: h >= w ? 'vertical' : 'horizontal',
      source_text: '', translated_text: '',
    });
    select([created.id]);
    setToolMode('select');
    inspect();
    return [...regions, created];
  });

  const handleDeleteRegions = (ids: string[]) => edit(async (p) => {
    const rows = await api.deleteRegions(p.id, ids);
    select(selected.filter((id) => !ids.includes(id)));
    return rows;
  }, true);

  const handleMergeSelected = () => edit(async (p) => {
    const rows = await api.mergeRegions({ page_id: p.id, region_ids: selected });
    const retained = rows.find((r) => selected.includes(r.id));
    select(retained ? [retained.id] : []);
    notify('info', '已合并所选气泡框');
    return rows;
  }, true);

  const handleSmartBreak = async (id: string, stripOnly = false) => {
    const target = regions.find((r) => r.id === id);
    if (!target || !page) return;
    const count = estimateMaxCharsPerLine(target, page.width || 800, page.height || 1200);
    const translated_text = stripOnly ? stripManualLineBreaks(target.translated_text) : smartBreakCjkText(target.translated_text, count);
    if (translated_text !== target.translated_text) await handleUpdateRegion({ ...target, translated_text, manual_edited: true });
  };

  const handleUndoRedo = async (dir: 'undo' | 'redo') => {
    if (!page) return;
    const target = dir === 'undo' ? history.peekUndo(page.id) : history.peekRedo(page.id);
    if (!target) return;
    await edit(async (p, prev) => {
      const old = new Map(target.links.map((link) => [link.id, link.region_id]));
      const keep = new Set(target.regions.map((r) => r.id));
      const links = prev.links.map(({ id, region_id }) => {
        const next = old.has(id) ? old.get(id) : region_id;
        return { id, region_id: next && keep.has(next) ? next : null };
      });
      const rows = await api.syncPageRegionsSnapshot(p.id, p.updated_at, target.regions, prev.regions, links, prev.links);
      if (dir === 'undo') history.commitUndo(p.id, prev);
      else history.commitRedo(p.id, prev);
      select(selected.filter((id) => rows.some((r) => r.id === id)));
      notify('info', dir === 'undo' ? '已撤销' : '已重做');
      return rows;
    }, true, true);
  };

  const keyHandlerRef = useRef<(ev: KeyboardEvent) => void>(() => {});
  keyHandlerRef.current = (ev: KeyboardEvent) => {
    if (ev.defaultPrevented || ev.isComposing || document.querySelector('dialog[open]')) return;
    const el = ev.target as HTMLElement | null;
    if (el?.closest('input, textarea, select, [contenteditable], [popover]')) return;
    if (ev.key === 'Escape') { escape(); return; }
    if (!ready || currentActivity()) return;
    const key = ev.key.toLowerCase();
    if ((ev.ctrlKey || ev.metaKey) && (key === 'z' || key === 'y')) {
      ev.preventDefault();
      void handleUndoRedo(key === 'y' || ev.shiftKey ? 'redo' : 'undo');
    } else if (ev.key === 'Delete' && selected.length) {
      ev.preventDefault();
      const hasLocked = selected.some((id) => {
        const r = regions.find((item) => item.id === id);
        return r && (r.translation_locked || r.inpaint_locked || r.region_locked);
      });
      if (hasLocked) {
        notify('error', '所选气泡包含已锁定项，请先解锁再删除');
        return;
      }
      void handleDeleteRegions(selected);
    }
  };

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => keyHandlerRef.current(ev);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return { handleUpdateRegion, handleCreateRegionBox, handleDeleteRegions, handleMergeSelected, handleSmartBreak, handleUndoRedo };
}
