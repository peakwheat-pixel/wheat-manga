import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { clampPageIndex, stepSpreadIndex } from '@/lib/readerLayout';
import { DEFAULT_READER_PREFS, parseReaderPrefs, resolveReaderKeyAction, type ReaderPrefs } from '@/lib/readerPrefs';
import { trackReadingSave } from '@/lib/readingSaves';
import { createSerializedSaver } from '@/lib/serializedSaver';
import { api } from '@/lib/tauri';
import { DEFAULT_TYPESET_POLICY, parseTypesetPolicy, type TypesetPolicy } from '@/lib/typesetPolicy';
import type { ChapterSummary, FontItem, IssueKind, IssueMarkerItem, PageItem, ReadingStateItem, RegionItem } from '@/lib/types';

function parseBookmarks(jsonStr: string): number[] {
  try {
    const arr = JSON.parse(jsonStr);
    if (!Array.isArray(arr)) return [];
    return Array.from(new Set(arr.filter((n): n is number => typeof n === 'number' && n >= 0))).sort((a, b) => a - b);
  } catch {
    return [];
  }
}

export function useReaderState(
  selectedBookId: string | null,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [chapters, setChapters] = useState<ChapterSummary[]>([]);
  const [state, setState] = useState<ReadingStateItem | null>(null);
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [typesetPolicy, setTypesetPolicy] = useState<TypesetPolicy>(DEFAULT_TYPESET_POLICY);
  const [readerPrefs, setReaderPrefs] = useState<ReaderPrefs>(DEFAULT_READER_PREFS);
  const [issues, setIssues] = useState<IssueMarkerItem[]>([]);
  const [regionsMap, setRegionsMap] = useState<Record<string, RegionItem[]>>({});
  const [showTranslated, setShowTranslated] = useState(true);
  const [immersive, setImmersive] = useState(false);
  const [navOpen, setNavOpen] = useState(true);
  const [navTab, setNavTab] = useState<'toc' | 'pages'>('toc');
  const [coverSingle, setCoverSingle] = useState(true);
  const [jumpTarget, setJumpTarget] = useState<{ pageIndex: number; seq: number } | null>(null);
  const [pinMode, setPinMode] = useState(false);
  const [pendingPin, setPendingPin] = useState<{ pageId: string; pageIndex: number; posX: number; posY: number } | null>(null);
  const [exportOpen, setExportOpen] = useState(false);

  const loadedPagesRef = useRef<Set<string>>(new Set());
  const jumpSeqRef = useRef(0);
  const stateRef = useRef(state);
  const activeBookRef = useRef(selectedBookId);
  stateRef.current = state;
  activeBookRef.current = selectedBookId;

  useEffect(() => {
    void Promise.all([api.listFonts(), api.getSettingsMap().catch(() => null)]).then(([list, settings]) => {
      setFonts(list);
      setTypesetPolicy(parseTypesetPolicy(settings));
      setReaderPrefs(parseReaderPrefs(settings));
      list.filter((f) => f.source === 'custom').slice(0, 12).forEach((f) => {
        void ensureCustomFontLoaded(f).catch(() => undefined);
      });
    }).catch(() => undefined);
  }, []);

  useEffect(() => {
    let cancelled = false;
    setRegionsMap({});
    loadedPagesRef.current.clear();
    setPendingPin(null);
    setPinMode(false);
    if (!selectedBookId) {
      setPages([]);
      setChapters([]);
      setState(null);
      setIssues([]);
      return;
    }
    const targetBookId = selectedBookId;
    Promise.all([
      api.listBookPages(targetBookId),
      api.listBookChapters(targetBookId),
      api.getReadingState(targetBookId),
      api.listIssueMarkers(targetBookId),
    ])
      .then(([pList, cList, rState, iss]) => {
        if (cancelled || activeBookRef.current !== targetBookId) return;
        setPages(pList);
        setChapters(cList);
        setState(rState);
        setIssues(iss);
      })
      .catch((err) => {
        if (!cancelled) onNotify('error', String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [selectedBookId, onNotify]);

  const ensurePageRegions = useCallback((pageId: string) => {
    if (loadedPagesRef.current.has(pageId)) return;
    loadedPagesRef.current.add(pageId);
    const bookAtStart = activeBookRef.current;
    void api.listPageRegions(pageId)
      .then((list) => {
        if (activeBookRef.current !== bookAtStart) return;
        setRegionsMap((cur) => ({ ...cur, [pageId]: list }));
      })
      .catch(() => {
        loadedPagesRef.current.delete(pageId);
      });
  }, []);

  // 阅读状态串行化保存：快速翻页 / 滚动时同一时刻只有一个保存在途，排队期间只保留最新快照，
  // 先发后至的旧快照不会把数据库里的进度覆盖回去
  const stateSaver = useMemo(
    () => createSerializedSaver<ReadingStateItem | null>(
      (value) => (value ? api.saveReadingState(value) : Promise.resolve()),
      (err) => onNotify('error', String(err)),
    ),
    [onNotify],
  );
  const saveState = useCallback(async (patch: Partial<ReadingStateItem>) => {
    const cur = stateRef.current;
    if (!cur || cur.book_id !== activeBookRef.current) return;
    const next: ReadingStateItem = { ...cur, ...patch };
    setState(next);
    stateRef.current = next;
    await trackReadingSave(cur.book_id, stateSaver.request(() => stateRef.current));
  }, [stateSaver]);

  const pageIdx = useMemo(
    () => (state ? clampPageIndex(state.current_page_index, pages.length) : 0),
    [state?.current_page_index, pages.length],
  );

  useEffect(() => {
    if (pages.length === 0 || !state || state.layout_mode === 'strip') return;
    for (let d = -1; d <= 2; d += 1) {
      const p = pages[pageIdx + d];
      if (p) ensurePageRegions(p.id);
    }
  }, [pages, pageIdx, state?.layout_mode, ensurePageRegions]);

  const bookmarks = useMemo(() => parseBookmarks(state?.bookmarks_json ?? '[]'), [state?.bookmarks_json]);

  const toggleBookmark = useCallback((idx: number) => {
    const next = bookmarks.includes(idx) ? bookmarks.filter((n) => n !== idx) : [...bookmarks, idx].sort((a, b) => a - b);
    void saveState({ bookmarks_json: JSON.stringify(next) });
  }, [bookmarks, saveState]);

  const jumpToPage = useCallback((idx: number) => {
    const target = clampPageIndex(idx, pages.length);
    jumpSeqRef.current += 1;
    setJumpTarget({ pageIndex: target, seq: jumpSeqRef.current });
    void saveState({ current_page_index: target, scroll_offset_y: 0 });
  }, [pages.length, saveState]);

  const stepPage = useCallback((deltaPages: number) => {
    if (!state || pages.length === 0) return;
    if (state.layout_mode === 'strip') {
      const target = clampPageIndex(pageIdx + deltaPages, pages.length);
      if (target !== pageIdx) jumpToPage(target);
      return;
    }
    const target = stepSpreadIndex(pageIdx, deltaPages, pages.length, state.layout_mode, coverSingle);
    if (target !== pageIdx) void saveState({ current_page_index: target, scroll_offset_y: 0 });
  }, [state, pages.length, pageIdx, coverSingle, saveState, jumpToPage]);

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      if (document.querySelector('dialog[open]')) return;
      const el = ev.target as HTMLElement | null;
      if (el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable)) return;
      if (!state) {
        if (ev.key === 'Escape') {
          setPinMode(false);
          setPendingPin(null);
          setImmersive(false);
        }
        return;
      }
      const action = resolveReaderKeyAction(ev, state.layout_mode, state.read_direction === 'rtl');
      if (!action) return;
      if (action.type === 'escape') {
        setPinMode(false);
        setPendingPin(null);
        setImmersive(false);
        return;
      }
      ev.preventDefault();
      if (action.type === 'toggle_immersive') setImmersive((v) => !v);
      else if (action.type === 'toggle_bookmark') toggleBookmark(pageIdx);
      else if (action.type === 'toggle_nav') {
        if (immersive) {
          setImmersive(false);
          setNavOpen(true);
        } else {
          setNavOpen((v) => !v);
        }
      }
      else if (action.type === 'step') stepPage(action.delta);
      else if (action.type === 'jump_edge' && pages.length > 0) {
        void saveState({ current_page_index: action.edge === 'start' ? 0 : pages.length - 1, scroll_offset_y: 0 });
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [state, immersive, pageIdx, pages.length, stepPage, toggleBookmark, saveState]);

  const submitPinIssue = async (kind: IssueKind, note: string) => {
    if (!selectedBookId || !pendingPin) return;
    try {
      const created = await api.createIssueMarker({
        book_id: selectedBookId,
        page_id: pendingPin.pageId,
        pos_x: pendingPin.posX,
        pos_y: pendingPin.posY,
        kind,
        note: note.trim() || '阅读顺手打点',
      });
      setIssues((cur) => [created, ...cur]);
      setPendingPin(null);
      setPinMode(false);
      onNotify('info', `已钉选问题到第 ${pendingPin.pageIndex + 1} 页，可在工作台消项`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  return {
    pages, chapters, state, fonts, typesetPolicy, readerPrefs, issues, regionsMap, pageIdx, bookmarks,
    showTranslated, immersive, navOpen, navTab, coverSingle, jumpTarget, pinMode, pendingPin, exportOpen,
    setShowTranslated, setImmersive, setNavOpen, setNavTab, setCoverSingle, setPinMode, setPendingPin, setExportOpen,
    saveState, ensurePageRegions, toggleBookmark, stepPage, jumpToPage, submitPinIssue,
  };
}
