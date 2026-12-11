import { useEffect, useRef } from 'react';
import { estimateMaxCharsPerLine, smartBreakCjkText, stripManualLineBreaks } from '@/lib/cjkLineBreak';
import { api } from '@/lib/tauri';
import { currentActivity, setActivity } from '@/lib/workbenchActivity';
import { isStaleHistoryError, stripStaleHistoryPrefix } from '@/components/workbench/historyErrors';
import { drainQueue, regionLabel } from '@/components/workbench/regionUpdateQueue';
import { selectionHasLockedRegion } from '@/components/workbench/regionLockCheck';
import type { PageSnapshot } from '@/components/workbench/regionJob';
import type { RegionUpdate } from '@/components/workbench/regionPatch';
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
  const pageRef = useRef(page);
  const readyRef = useRef(ready);
  const regionsRef = useRef(regions);
  const issuesRef = useRef(issues);
  pageRef.current = page;
  readyRef.current = ready;
  regionsRef.current = regions;
  issuesRef.current = issues;

  const pendingUpdatesRef = useRef<Map<string, RegionItem>>(new Map());
  const inFlightUpdateRef = useRef<RegionItem | null>(null);
  const drainingRef = useRef(false);
  const drainWaitersRef = useRef<Array<() => void>>([]);
  const snapshotFrom = (p: PageItem, rows: RegionItem[]): Snapshot => ({
    regions: rows,
    links: issuesRef.current.filter((m) => m.page_id === p.id).map(({ id, region_id }) => ({ id, region_id })),
  });
  const snapshot = (): Snapshot => ({
    regions,
    links: issues.filter((m) => m.page_id === page?.id).map(({ id, region_id }) => ({ id, region_id })),
  });
  /** 外部变更（单框任务、应用排版、笔刷、流水线）开始前取当前页的快照 */
  const capturePageSnapshot = (): PageSnapshot | null => {
    const p = pageRef.current;
    return p?.id ? { pageId: p.id, ...snapshotFrom(p, regionsRef.current) } : null;
  };

  /** 变更成功后调用：把变更前的快照作为一步入栈，不清空此前的历史。
   *  这类操作会更新页面版本号，撤销时以最新版本为基线把旧内容写回 */
  const pushExternalHistory = (before: PageSnapshot | null, kind: 'external' | 'pixels') => {
    if (before && pageRef.current?.id === before.pageId) history.pushHistory(before.pageId, before, kind);
  };

  /** 流水线、整卷应用排版这类会改写全书页面版本号的变更结束：当前页把变更前的样子入栈，其余页的历史作废 */
  const finishBookWideChange = (before: PageSnapshot | null) => {
    pushExternalHistory(before, 'external');
    history.clearExcept(pageRef.current?.id ?? null);
  };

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
      if (undo && isStaleHistoryError(err)) {
        history.clearHistory(page.id);
        await reload();
      }
      notify('error', stripStaleHistoryPrefix(err));
    } finally {
      setActivity(null);
    }
  }

  const waitForDrain = () => new Promise<void>((resolve) => {
    if (!drainingRef.current) { resolve(); return; }
    drainWaitersRef.current.push(resolve);
  });
  const drainRegionUpdates = async () => {
    drainingRef.current = true;
    setActivity('saving');
    let failures: Array<{ item: RegionItem; error: unknown }> = [];
    try {
      failures = await drainQueue(pendingUpdatesRef.current, async (draft) => {
        const curPage = pageRef.current;
        const curRows = regionsRef.current;
        const latest = curRows.find((r) => r.id === draft.id);
        // 页面已锁定、已切到别的页、或气泡已被删掉：这一条无处可写
        if (!curPage || !readyRef.current || curPage.page_locked || curPage.id !== draft.page_id || !latest) return 'skipped';
        const prev = snapshotFrom(curPage, curRows);
        inFlightUpdateRef.current = draft;
        const saved = await api.updateRegion({
          ...draft,
          updated_at: latest.updated_at,
          text_align: (draft.text_align as 'start' | 'center' | 'end') || 'center',
          inpaint_mode: (draft.inpaint_mode as 'lama' | 'auto' | 'solid_fill' | 'custom') || 'lama',
        } as RegionItem & { text_align: 'start' | 'center' | 'end'; inpaint_mode: 'lama' | 'auto' | 'solid_fill' | 'custom' });
        inFlightUpdateRef.current = null;
        const nextRows = curRows.map((r) => (r.id === saved.id ? saved : r));
        regionsRef.current = nextRows;
        history.pushHistory(curPage.id, prev);
        publish(curPage.id, nextRows);
        return 'saved';
      });
    } finally {
      inFlightUpdateRef.current = null;
      drainingRef.current = false;
      setActivity(null);
      const waiters = drainWaitersRef.current.splice(0);
      waiters.forEach((resolve) => resolve());
    }
    if (failures.length > 0) {
      const labels = failures.map(({ item }) => regionLabel(regionsRef.current, item.id, item.source_text ?? '')).join('、');
      notify('error', `${labels}保存失败（${failures.map(({ error }) => stripStaleHistoryPrefix(error)).join('；')}）。未保存的修改已保留，下次编辑时会重试`);
    }
  };

  const handleUpdateRegion = (next: RegionItem, apply?: Parameters<RegionUpdate>[1]): Promise<void> => {
    const curPage = pageRef.current;
    if (!curPage || !readyRef.current || curPage.page_locked) return Promise.resolve();
    const act = currentActivity();
    if (act === 'pipeline' || act === 'region') {
      notify('info', '当前正在处理流水线或单框任务，请稍后重试');
      return Promise.resolve();
    }
    if (act === 'saving' && !drainingRef.current) {
      notify('info', '正在保存上一步修改，请稍后重试');
      return Promise.resolve();
    }
    if (apply) {
      const inFlight = inFlightUpdateRef.current;
      const base = pendingUpdatesRef.current.get(next.id)
        ?? (inFlight?.id === next.id ? inFlight : regionsRef.current.find((r) => r.id === next.id));
      if (!base || base.page_id !== next.page_id || curPage.id !== next.page_id) return Promise.resolve();
      next = apply(base);
    }
    pendingUpdatesRef.current.set(next.id, next);
    if (drainingRef.current) return waitForDrain();
    return drainRegionUpdates();
  };

  const handleApplyStyleToPage = (styleSource: RegionItem, includeFontSize = false) => edit(async (p, prev) => {
    const targetCount = prev.regions.filter((r) => !r.region_locked).length;
    if (targetCount === 0) {
      notify('info', '本页没有可同步的未锁定气泡');
      return prev.regions;
    }
    const nextRegions = prev.regions.map((r) => (
      r.region_locked
        ? r
        : {
            ...r,
            font_family: styleSource.font_family,
            font_size: includeFontSize ? styleSource.font_size : r.font_size,
            writing_mode: styleSource.writing_mode,
            text_align: styleSource.text_align,
            line_height: styleSource.line_height,
            letter_spacing: styleSource.letter_spacing,
            text_color: styleSource.text_color,
            stroke_color: styleSource.stroke_color,
            stroke_width: styleSource.stroke_width,
            manual_edited: true,
          }
    ));
    const rows = await api.syncPageRegionsSnapshot(p.id, p.updated_at, nextRegions, prev.regions, prev.links, prev.links);
    notify('info', includeFontSize
      ? `已将样式（含字号）同步到本页 ${targetCount} 个未锁定气泡`
      : `已将字体与样式同步到本页 ${targetCount} 个未锁定气泡（保留各自字号）`);
    return rows;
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

  /** 删除与合并的统一前置检查：所选里只要有锁定项就拦下并说明原因（各入口与键盘路径共用） */
  const rejectLockedSelection = (action: string): boolean => {
    if (!selectionHasLockedRegion(regions, selected)) return false;
    notify('error', `所选气泡包含已锁定项，请先解锁再${action}`);
    return true;
  };

  const handleDeleteRegions = (ids: string[]) => {
    if (rejectLockedSelection('删除')) return Promise.resolve();
    return edit(async (p) => {
      const rows = await api.deleteRegions(p.id, ids);
      select(selected.filter((id) => !ids.includes(id)));
      return rows;
    }, true);
  };

  const handleMergeSelected = () => {
    if (rejectLockedSelection('合并')) return Promise.resolve();
    return edit(async (p) => {
      const rows = await api.mergeRegions({ page_id: p.id, region_ids: selected });
      const retained = rows.find((r) => selected.includes(r.id));
      select(retained ? [retained.id] : []);
      notify('info', '已合并所选气泡框');
      return rows;
    }, true);
  };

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
    // 底图像素操作（笔刷、重擦）改不回去：只出栈并提示，不写回（那一步的气泡内容与现在相同）
    if (dir === 'undo' && history.peekUndoKind(page.id) === 'pixels') {
      history.commitUndo(page.id, snapshot());
      notify('info', '底图的修改不可撤销，已跳过这一步；可以继续撤销更早的文本与样式修改');
      return;
    }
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
      void handleDeleteRegions(selected);
    }
  };

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => keyHandlerRef.current(ev);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
  return {
    savingRegionEdits: drainingRef.current,
    handleUpdateRegion,
    handleApplyStyleToPage,
    handleCreateRegionBox,
    handleDeleteRegions,
    handleMergeSelected,
    handleSmartBreak,
    handleUndoRedo,
    capturePageSnapshot,
    pushExternalHistory,
    finishBookWideChange,
  };
}
