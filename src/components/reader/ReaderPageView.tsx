import { useCallback, useEffect, useMemo, useRef } from 'react';
import { ReaderPageSurface } from '@/components/reader/ReaderPageSurface';
import { getDoubleSpreadIndices } from '@/lib/readerLayout';
import type { FontItem, IssueMarkerItem, PageItem, ReadingStateItem, RegionItem } from '@/lib/types';

interface ReaderPageViewProps {
  pages: PageItem[];
  pageIdx: number;
  state: ReadingStateItem;
  coverSingle: boolean;
  jumpTarget: { pageIndex: number; seq: number } | null;
  regionsMap: Record<string, RegionItem[]>;
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  showTranslated: boolean;
  pinMode: boolean;
  onEnsureRegions: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
  onScrollMemory: (scrollY: number, currentPageIdx: number) => void;
}

const EMPTY_REGIONS: RegionItem[] = [];
const EMPTY_ISSUES: IssueMarkerItem[] = [];
type StripAnchor = { kind: 'saved' } | { kind: 'jump'; pageIndex: number };

export function ReaderPageView(props: ReaderPageViewProps) {
  const {
    pages, pageIdx, state, coverSingle, jumpTarget, regionsMap, issues, fonts, showTranslated,
    pinMode, onEnsureRegions, onPinAt, onScrollMemory,
  } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const restoredForBookRef = useRef<string | null>(null);
  const targetAnchorRef = useRef<StripAnchor | null>(null);
  const restoringUntilRef = useRef(0);
  const userScrolledRef = useRef(false);
  const lastJumpSeqRef = useRef<number | null>(null);
  const debounceRef = useRef<number | null>(null);
  const pendingScrollRef = useRef<{ y: number; idx: number } | null>(null);

  const issuesByPage = useMemo(() => {
    const map = new Map<string, IssueMarkerItem[]>();
    for (const m of issues) {
      const list = map.get(m.page_id);
      if (list) list.push(m);
      else map.set(m.page_id, [m]);
    }
    return map;
  }, [issues]);

  const cancelPendingScrollSave = useCallback(() => {
    if (debounceRef.current) {
      window.clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    pendingScrollRef.current = null;
  }, []);

  useEffect(() => {
    return () => {
      if (debounceRef.current) {
        window.clearTimeout(debounceRef.current);
        debounceRef.current = null;
        if (pendingScrollRef.current) {
          onScrollMemory(pendingScrollRef.current.y, pendingScrollRef.current.idx);
          pendingScrollRef.current = null;
        }
      }
    };
  }, [state.book_id, state.layout_mode, onScrollMemory]);

  const applyAnchorPosition = useCallback((anchor: StripAnchor) => {
    const box = scrollRef.current;
    if (!box) return;
    restoringUntilRef.current = Date.now() + 250;
    if (anchor.kind === 'jump') {
      const target = box.querySelector<HTMLElement>(`[data-page-idx="${anchor.pageIndex}"]`);
      if (target) box.scrollTop = target.offsetTop;
      return;
    }
    if (state.scroll_offset_y > 0) {
      box.scrollTop = state.scroll_offset_y;
      if (Math.abs(box.scrollTop - state.scroll_offset_y) > 40 && state.current_page_index > 0) {
        const target = box.querySelector<HTMLElement>(`[data-page-idx="${state.current_page_index}"]`);
        if (target) box.scrollTop = target.offsetTop;
      }
    } else if (state.current_page_index > 0) {
      const target = box.querySelector<HTMLElement>(`[data-page-idx="${state.current_page_index}"]`);
      if (target) box.scrollTop = target.offsetTop;
    }
  }, [state.scroll_offset_y, state.current_page_index]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip' || pages.length === 0) {
      restoredForBookRef.current = null;
      return;
    }
    const key = `${state.book_id}:strip`;
    if (restoredForBookRef.current === key) return;
    restoredForBookRef.current = key;
    userScrolledRef.current = false;
    targetAnchorRef.current = { kind: 'saved' };
    const raf1 = requestAnimationFrame(() => {
      applyAnchorPosition({ kind: 'saved' });
      requestAnimationFrame(() => applyAnchorPosition({ kind: 'saved' }));
    });
    return () => cancelAnimationFrame(raf1);
  }, [state.book_id, state.layout_mode, pages.length, applyAnchorPosition]);

  useEffect(() => {
    if (!jumpTarget || jumpTarget.seq === lastJumpSeqRef.current || state.layout_mode !== 'strip') return;
    lastJumpSeqRef.current = jumpTarget.seq;
    cancelPendingScrollSave();
    userScrolledRef.current = false;
    const anchor: StripAnchor = { kind: 'jump', pageIndex: jumpTarget.pageIndex };
    targetAnchorRef.current = anchor;
    applyAnchorPosition(anchor);
  }, [jumpTarget, state.layout_mode, cancelPendingScrollSave, applyAnchorPosition]);

  const handleImageLayout = useCallback(() => {
    const anchor = targetAnchorRef.current;
    if (!userScrolledRef.current && anchor) {
      applyAnchorPosition(anchor);
      if (anchor.kind === 'jump') {
        const box = scrollRef.current;
        const target = box?.querySelector<HTMLElement>(`[data-page-idx="${anchor.pageIndex}"]`);
        if (target) onScrollMemory(target.offsetTop, anchor.pageIndex);
      }
    }
  }, [applyAnchorPosition, onScrollMemory]);

  const handleStripScroll = () => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip') return;
    if (Date.now() < restoringUntilRef.current) return;
    userScrolledRef.current = true;
    targetAnchorRef.current = null;
    const y = el.scrollTop;
    let visIdx = pageIdx;
    const children = el.querySelectorAll<HTMLElement>('[data-page-idx]');
    for (const child of children) {
      if (child.offsetTop + child.offsetHeight * 0.4 >= y) {
        visIdx = Number(child.dataset.pageIdx ?? pageIdx);
        break;
      }
    }
    pendingScrollRef.current = { y, idx: visIdx };
    if (debounceRef.current) window.clearTimeout(debounceRef.current);
    debounceRef.current = window.setTimeout(() => {
      debounceRef.current = null;
      const cur = pendingScrollRef.current;
      pendingScrollRef.current = null;
      if (cur) onScrollMemory(cur.y, cur.idx);
    }, 300);
  };

  if (pages.length === 0) {
    return (
      <div className="flex flex-1 items-center justify-center rounded-xl bg-slate-950 text-sm text-slate-400">
        暂无可阅读页面
      </div>
    );
  }

  if (state.layout_mode === 'strip') {
    return (
      <div ref={scrollRef} onScroll={handleStripScroll} className="flex-1 overflow-y-auto rounded-xl bg-slate-950 p-4">
        <div className="mx-auto flex max-w-3xl flex-col items-center gap-2">
          {pages.map((p) => (
            <ReaderPageSurface
              key={p.id}
              page={p}
              regions={regionsMap[p.id] ?? EMPTY_REGIONS}
              issues={issuesByPage.get(p.id) ?? EMPTY_ISSUES}
              fonts={fonts}
              showTranslated={showTranslated}
              pinMode={pinMode}
              lazyRegions
              className="w-full"
              onVisible={onEnsureRegions}
              onImageLayout={handleImageLayout}
              onPinAt={onPinAt}
            />
          ))}
        </div>
      </div>
    );
  }

  const spreadIndices =
    state.layout_mode === 'double' ? getDoubleSpreadIndices(pageIdx, pages.length, coverSingle) : [pageIdx];
  const spreadPages = spreadIndices.map((idx) => pages[idx]).filter((p): p is PageItem => Boolean(p));
  const ordered = spreadPages.length === 2 && state.read_direction === 'rtl' ? [spreadPages[1], spreadPages[0]] : spreadPages;

  return (
    <div className="flex flex-1 items-center justify-center overflow-auto rounded-xl bg-slate-950 p-4">
      <div className={`flex items-center justify-center gap-3 ${ordered.length === 2 ? 'w-full max-w-6xl' : 'w-full max-w-2xl'}`}>
        {ordered.map((p) => (
          <ReaderPageSurface
            key={p.id}
            page={p}
            regions={regionsMap[p.id] ?? EMPTY_REGIONS}
            issues={issuesByPage.get(p.id) ?? EMPTY_ISSUES}
            fonts={fonts}
            showTranslated={showTranslated}
            pinMode={pinMode}
            className={ordered.length === 2 ? 'w-1/2' : 'w-full'}
            onVisible={onEnsureRegions}
            onPinAt={onPinAt}
          />
        ))}
      </div>
    </div>
  );
}
