import { useCallback, useRef, useState } from 'react';
import { api } from '@/lib/tauri';
import type { IssueKind, IssueMarkerItem, PageItem, WorkbenchToolMode } from '@/lib/types';

export function useWorkbenchIssues(
  selectedBookId: string | null,
  activePage: PageItem | null,
  pages: PageItem[],
  setActivePageIdx: (idx: number) => void,
  setSelectedRegionIds: (ids: string[]) => void,
  setToolMode: (mode: WorkbenchToolMode) => void,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [issues, setIssues] = useState<IssueMarkerItem[]>([]);
  const [issuesLoaded, setIssuesLoaded] = useState(false);
  const [focusedIssueId, setFocusedIssueId] = useState<string | null>(null);
  const [pendingIssuePin, setPendingIssuePin] = useState<{ posX: number; posY: number; regionId?: string } | null>(null);
  const [focusPoint, setFocusPoint] = useState<{ pageId: string; x: number; y: number; seq: number } | null>(null);

  const sequence = useRef(0);
  const loadIssues = useCallback(async (bid: string) => {
    const seq = ++sequence.current;
    try {
      const rows = await api.listIssueMarkers(bid);
      if (seq === sequence.current) { setIssues(rows); setIssuesLoaded(true); }
    } catch (err) {
      if (seq === sequence.current) { setIssuesLoaded(false); onNotify('error', String(err)); }
    }
  }, [onNotify]);

  const resetIssuesState = useCallback(() => {
    setIssuesLoaded(false);
    setIssues([]);
    setFocusedIssueId(null);
    setPendingIssuePin(null);
    setFocusPoint(null);
  }, []);

  /** 返回是否创建成功：调用方据此决定要不要清空刚输入的备注 */
  const handleCreateIssue = async (input: {
    kind: IssueKind;
    note: string;
    posX: number | null;
    posY: number | null;
    regionId?: string | null;
  }): Promise<boolean> => {
    if (!selectedBookId || !activePage) return false;
    try {
      const created = await api.createIssueMarker({
        book_id: selectedBookId,
        page_id: activePage.id,
        region_id: input.regionId ?? null,
        pos_x: input.posX,
        pos_y: input.posY,
        kind: input.kind,
        note: input.note,
      });
      setIssues((cur) => [created, ...cur]);
      setPendingIssuePin(null);
      setFocusedIssueId(created.id);
      setToolMode('select');
      return true;
    } catch (err) { onNotify('error', String(err)); return false; }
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
    if (issue.pos_x !== null && issue.pos_y !== null) {
      setFocusPoint({ pageId: issue.page_id, x: issue.pos_x, y: issue.pos_y, seq: Date.now() });
    }
  };

  return {
    issues, issuesLoaded, focusedIssueId, pendingIssuePin, focusPoint,
    setPendingIssuePin, setFocusedIssueId, setFocusPoint, loadIssues, resetIssuesState,
    handleCreateIssue, handleUpdateIssue, handleDeleteIssue, handleJumpToIssue,
  };
}
