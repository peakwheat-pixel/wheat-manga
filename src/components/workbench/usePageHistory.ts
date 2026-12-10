import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { PageHistoryStore, type HistoryKind, type Snapshot } from '@/components/workbench/pageHistoryStore';

export type { Snapshot } from '@/components/workbench/pageHistoryStore';

/** 按 pageId 隔离的页面级 Undo / Redo 历史栈：支持 peek/commit 两阶段防止写入失败丢历史。
 *  栈本身在 `PageHistoryStore` 里，与界面框架无关 */
export function usePageHistory() {
  const storeRef = useRef<PageHistoryStore | null>(null);
  if (storeRef.current === null) storeRef.current = new PageHistoryStore();
  const store = storeRef.current;
  const [, setVersion] = useState(0);
  const bump = useCallback(() => setVersion((v) => v + 1), []);
  useEffect(() => store.subscribe(bump), [store, bump]);
  return useMemo(() => ({
    pushHistory: (pageId: string, prevRegions: Snapshot, kind: HistoryKind = 'edit') => store.push(pageId, prevRegions, kind),
    peekUndo: (pageId: string) => store.peekUndo(pageId),
    peekUndoKind: (pageId: string) => store.peekUndoKind(pageId),
    commitUndo: (pageId: string, currentRegions: Snapshot) => store.commitUndo(pageId, currentRegions),
    peekRedo: (pageId: string) => store.peekRedo(pageId),
    commitRedo: (pageId: string, currentRegions: Snapshot) => store.commitRedo(pageId, currentRegions),
    canUndo: (pageId: string | null) => store.canUndo(pageId),
    canRedo: (pageId: string | null) => store.canRedo(pageId),
    clearHistory: (pageId: string) => store.clear(pageId),
    clearExcept: (keepPageId: string | null) => store.clearExcept(keepPageId),
    clearAll: () => store.clearAll(),
  }), [store]);
}
