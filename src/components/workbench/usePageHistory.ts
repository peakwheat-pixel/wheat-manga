import { useCallback, useRef, useState } from 'react';
import type { RegionItem } from '@/lib/types';

interface PageHistoryEntry {
  past: RegionItem[][];
  future: RegionItem[][];
}

const MAX_HISTORY_STEPS = 50;

function cloneRegions(list: RegionItem[]): RegionItem[] {
  return typeof structuredClone === 'function'
    ? structuredClone(list)
    : (JSON.parse(JSON.stringify(list)) as RegionItem[]);
}

/** 按 pageId 隔离的页面级 Undo / Redo 历史栈（单页上限 50 步） */
export function usePageHistory() {
  const mapRef = useRef<Map<string, PageHistoryEntry>>(new Map());
  const [, setVersion] = useState(0);

  const bump = useCallback(() => setVersion((v) => v + 1), []);

  const pushHistory = useCallback((pageId: string, prevRegions: RegionItem[]) => {
    const entry = mapRef.current.get(pageId) ?? { past: [], future: [] };
    entry.past.push(cloneRegions(prevRegions));
    if (entry.past.length > MAX_HISTORY_STEPS) {
      entry.past.shift();
    }
    entry.future = [];
    mapRef.current.set(pageId, entry);
    bump();
  }, [bump]);

  const popUndo = useCallback((pageId: string, currentRegions: RegionItem[]): RegionItem[] | null => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.past.length === 0) return null;
    const prev = entry.past.pop()!;
    entry.future.push(cloneRegions(currentRegions));
    bump();
    return cloneRegions(prev);
  }, [bump]);

  const popRedo = useCallback((pageId: string, currentRegions: RegionItem[]): RegionItem[] | null => {
    const entry = mapRef.current.get(pageId);
    if (!entry || entry.future.length === 0) return null;
    const next = entry.future.pop()!;
    entry.past.push(cloneRegions(currentRegions));
    bump();
    return cloneRegions(next);
  }, [bump]);

  const canUndo = useCallback((pageId: string | null): boolean => {
    if (!pageId) return false;
    return (mapRef.current.get(pageId)?.past.length ?? 0) > 0;
  }, []);

  const canRedo = useCallback((pageId: string | null): boolean => {
    if (!pageId) return false;
    return (mapRef.current.get(pageId)?.future.length ?? 0) > 0;
  }, []);

  const clearHistory = useCallback((pageId: string) => {
    mapRef.current.delete(pageId);
    bump();
  }, [bump]);

  return { pushHistory, popUndo, popRedo, canUndo, canRedo, clearHistory };
}
