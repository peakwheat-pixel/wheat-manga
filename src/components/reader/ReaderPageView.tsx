import { useCallback, useEffect, useMemo, useRef } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent, PointerEvent as ReactPointerEvent } from 'react';
import { ReaderPageSurface } from '@/components/reader/ReaderPageSurface';
import { getDoubleSpreadIndices } from '@/lib/readerLayout';
import type { TypesetPolicy } from '@/lib/typesetPolicy';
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
  typesetPolicy: TypesetPolicy;
  showTranslated: boolean;
  pinMode: boolean;
  onEnsureRegions: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
  onScrollMemory: (scrollY: number, currentPageIdx: number) => void;
}

const EMPTY_REGIONS: RegionItem[] = [];
const EMPTY_ISSUES: IssueMarkerItem[] = [];
const SCROLL_SAVE_DEBOUNCE_MS = 300;
type StripAnchor = { kind: 'saved' } | { kind: 'jump'; pageIndex: number };

/** 会滚动容器的按键 */
const STRIP_SCROLL_KEYS = new Set([
  'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'PageUp', 'PageDown', 'Home', 'End', ' ',
]);

export function ReaderPageView(props: ReaderPageViewProps) {
  const {
    pages, pageIdx, state, coverSingle, jumpTarget, regionsMap, issues, fonts, typesetPolicy, showTranslated,
    pinMode, onEnsureRegions, onPinAt, onScrollMemory,
  } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const restoredForBookRef = useRef<string | null>(null);
  const targetAnchorRef = useRef<StripAnchor | null>(null);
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

  /** 立即把待保存的滚动位置落盘（清掉防抖计时器） */
  const flushPendingScrollSave = useCallback(() => {
    if (debounceRef.current) {
      window.clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    const cur = pendingScrollRef.current;
    pendingScrollRef.current = null;
    if (cur) onScrollMemory(cur.y, cur.idx);
  }, [onScrollMemory]);

  useEffect(() => {
    // 直接关闭窗口（而不是切换页面）时不会触发 effect cleanup：
    // 靠 pagehide / visibilitychange 把最后一段滚动位置落盘
    const onVisibilityChange = () => {
      if (document.visibilityState === 'hidden') flushPendingScrollSave();
    };
    window.addEventListener('pagehide', flushPendingScrollSave);
    document.addEventListener('visibilitychange', onVisibilityChange);
    return () => {
      window.removeEventListener('pagehide', flushPendingScrollSave);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      flushPendingScrollSave();
    };
  }, [state.book_id, state.layout_mode, flushPendingScrollSave]);

  // 书签锚点只在用户尚未接管时有效。接管与否只认真实滚动输入，不能靠 scroll 事件推断：
  // 慢图加载后的校准同样会触发 scroll 事件，据此判定会把正在阅读的用户拉回书签位置
  const markUserTookOver = useCallback(() => {
    userScrolledRef.current = true;
    targetAnchorRef.current = null;
  }, []);

  /** 滚动位置对应的可见页：取第一个已有 40% 高度越过视口顶部的页面 */
  const visibleIndexAt = useCallback(
    (el: HTMLDivElement, y: number) => {
      for (const child of el.querySelectorAll<HTMLElement>('[data-page-idx]')) {
        if (child.offsetTop + child.offsetHeight * 0.4 >= y) {
          return Number(child.dataset.pageIdx ?? pageIdx);
        }
      }
      return Math.max(0, pages.length - 1);
    },
    [pageIdx, pages.length],
  );

  const scheduleScrollSave = useCallback(
    (y: number, idxOverride?: number) => {
      const el = scrollRef.current;
      if (!el) return;
      pendingScrollRef.current = { y, idx: idxOverride ?? visibleIndexAt(el, y) };
      if (debounceRef.current) window.clearTimeout(debounceRef.current);
      debounceRef.current = window.setTimeout(() => {
        debounceRef.current = null;
        const cur = pendingScrollRef.current;
        pendingScrollRef.current = null;
        if (cur) onScrollMemory(cur.y, cur.idx);
      }, SCROLL_SAVE_DEBOUNCE_MS);
    },
    [onScrollMemory, visibleIndexAt],
  );

  const applyAnchorPosition = useCallback((anchor: StripAnchor) => {
    const box = scrollRef.current;
    if (!box) return;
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
    applyAnchorPosition({ kind: 'saved' });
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
    const box = scrollRef.current;
    const anchor = targetAnchorRef.current;
    if (!box || userScrolledRef.current || !anchor) return;
    applyAnchorPosition(anchor);
    // 页面高度随图片陆续布局而变化，校准后的实际位置可能与书签记录不同：
    // 按实际值回写，下次恢复才不会落到别处
    if (anchor.kind === 'jump') {
      if (box.querySelector(`[data-page-idx="${anchor.pageIndex}"]`)) {
        scheduleScrollSave(box.scrollTop, anchor.pageIndex);
      }
    } else {
      scheduleScrollSave(box.scrollTop);
    }
  }, [applyAnchorPosition, scheduleScrollSave]);

  const handleStripScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip') return;
    // 未接管时的 scroll 来自恢复、校准或图片布局位移，位置由校准流程负责回写
    if (!userScrolledRef.current) return;
    scheduleScrollSave(el.scrollTop);
  }, [state.layout_mode, scheduleScrollSave]);

  const handleStripPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    // 只有按在滚动条上（target 即容器自身且位于其客户区之外）才算滚动意图，点内容区不算
    if (e.target !== e.currentTarget) return;
    const el = scrollRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    if (e.clientX >= rect.left + el.clientWidth || e.clientY >= rect.top + el.clientHeight) {
      markUserTookOver();
    }
  };

  const handleStripKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (STRIP_SCROLL_KEYS.has(e.key)) markUserTookOver();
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
      <div
        ref={scrollRef}
        tabIndex={0}
        onScroll={handleStripScroll}
        onWheel={markUserTookOver}
        onTouchStart={markUserTookOver}
        onPointerDown={handleStripPointerDown}
        onKeyDown={handleStripKeyDown}
        className="relative flex-1 overflow-y-auto rounded-xl bg-slate-950 p-4 outline-none"
      >
        <div className="mx-auto flex max-w-3xl flex-col items-center gap-2">
          {pages.map((p) => (
            <ReaderPageSurface
              key={p.id}
              page={p}
              regions={regionsMap[p.id] ?? EMPTY_REGIONS}
              issues={issuesByPage.get(p.id) ?? EMPTY_ISSUES}
              fonts={fonts}
              typesetPolicy={typesetPolicy}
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
    <div className="flex flex-1 overflow-auto rounded-xl bg-slate-950 p-4">
      <div className={`m-auto flex shrink-0 items-center justify-center gap-3 ${ordered.length === 2 ? 'w-full max-w-6xl' : 'w-full max-w-2xl'}`}>
        {ordered.map((p) => (
          <ReaderPageSurface
            key={p.id}
            page={p}
            regions={regionsMap[p.id] ?? EMPTY_REGIONS}
            issues={issuesByPage.get(p.id) ?? EMPTY_ISSUES}
            fonts={fonts}
            typesetPolicy={typesetPolicy}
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
