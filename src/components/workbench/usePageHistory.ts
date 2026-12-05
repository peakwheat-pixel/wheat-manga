import { useCallback, useRef, useState } from 'react';
import type { RegionItem } from '@/lib/types';

export interface Snapshot {
  regions: RegionItem[];
  links: { id: string; region_id: string | null }[];
}

interface PageHistoryEntry {
  past: Snapshot[];
  future: Snapshot[];
}

const MAX_HISTORY_STEPS = 50;

function cloneRegions(list: Snapshot): Snapshot {
  return typeof structuredClone === 'function'
    ? structuredClone(list)
    : (JSON.parse(JSON.stringify(list)) as Snapshot);
}

/** 按 pageId 隔离的页面级 Undo / Redo 历史栈：支持 peek/commit 两阶段防止写入失败丢历史 */
export function usePageHistory() {
  const mapRef = useRef<Map<string, PageHistoryEntry>>(new Map());
  const [, setVersion] = useState(0);
  const bump = useCallback(() => setVersion((v) => v + 1), []);

  const pushHistory = useCallback((pageId: string, prevRegions: Snapshot) => {
    const entry = mapRef.current.get(pageId) ?? { past: [], future: [] };
    entry.past.push(cloneRegions(prevRegions));
    if (entry.past.length > MAX_HISTORY_STEPS) entry.past.shift();
    entry.future = [];
    mapRef.current.set(pageId, entry);
    bump();
  }, [bump]);

  const peekUndo = useCallback((pageId: string): Snapshot | null => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.past.length === 0) return null;
    return cloneRegions(entry.past[entry.past.length - 1]);
  }, []);

  const commitUndo = useCallback((pageId: string, currentRegions: Snapshot) => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.past.length === 0) return;
    entry.past.pop();
    entry.future.push(cloneRegions(currentRegions));
    bump();
  }, [bump]);

  const peekRedo = useCallback((pageId: string): Snapshot | null => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.future.length === 0) return null;
    return cloneRegions(entry.future[entry.future.length - 1]);
  }, []);

  const commitRedo = useCallback((pageId: string, currentRegions: Snapshot) => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.future.length === 0) return;
    entry.future.pop();
    entry.past.push(cloneRegions(currentRegions));
    bump();
  }, [bump]);

  const canUndo = useCallback((pageId: string | null): boolean => {
    return Boolean(pageId && (mapRef.current.get(pageId)?.past.length ?? 0) > 0);
  }, []);

  const canRedo = useCallback((pageId: string | null): boolean => {
    return Boolean(pageId && (mapRef.current.get(pageId)?.future.length ?? 0) > 0);
  }, []);

  const clearHistory = useCallback((pageId: string) => {
    if (mapRef.current.delete(pageId)) bump();
  }, [bump]);

  const clearAll = useCallback(() => {
    if (mapRef.current.size > 0) {
      mapRef.current.clear();
      bump();
    }
  }, [bump]);

  return {
    pushHistory, peekUndo, commitUndo, peekRedo, commitRedo,
    canUndo, canRedo, clearHistory, clearAll,
  };
}
