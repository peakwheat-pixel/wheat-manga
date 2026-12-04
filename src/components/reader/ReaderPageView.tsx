import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { PageTextCanvasLayer } from '@/components/workbench/PageTextCanvasLayer';
import { getDoubleSpreadIndices } from '@/lib/readerLayout';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { FontItem, IssueMarkerItem, PageItem, ReadingStateItem, RegionItem } from '@/lib/types';

interface ReaderPageSurfaceProps {
  page: PageItem;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  showTranslated: boolean;
  pinMode: boolean;
  lazyRegions?: boolean;
  className?: string;
  onVisible?: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
}

const ReaderPageSurface = memo(function ReaderPageSurface({
  page, regions, issues, fonts, showTranslated, pinMode, lazyRegions = false, className, onVisible, onPinAt,
}: ReaderPageSurfaceProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [nat, setNat] = useState({ w: page.width || 800, h: page.height || 1200 });
  const [dispW, setDispW] = useState(0);

  useLayoutEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const updateW = () => setDispW(el.clientWidth);
    updateW();
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateW) : null;
    ro?.observe(el);
    return () => ro?.disconnect();
  }, [page.id]);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || !onVisible) return;
    if (!lazyRegions || typeof IntersectionObserver === 'undefined') {
      onVisible(page.id);
      return;
    }
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          onVisible(page.id);
          io.disconnect();
        }
      },
      { rootMargin: '400px 0px' },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [page.id, lazyRegions, onVisible]);

  const natW = nat.w || page.width || 800;
  const natH = nat.h || page.height || 1200;
  const scale = dispW > 0 ? dispW / natW : 0;
  const src = showTranslated ? nmPageCleanUrl(page.id, page.updated_at) : nmPageRawUrl(page.id);

  return (
    <div
      ref={wrapRef}
      data-page-idx={page.page_index}
      style={{ aspectRatio: `${natW} / ${natH}` }}
      onClick={(ev) => {
        if (!pinMode) return;
        const rect = ev.currentTarget.getBoundingClientRect();
        const nx = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
        const ny = Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height));
        onPinAt(page.id, page.page_index, nx, ny);
      }}
      className={`relative overflow-hidden bg-slate-900/40 shadow-xl ${pinMode ? 'cursor-crosshair ring-2 ring-rose-500/70' : ''} ${className ?? ''}`}
    >
      <img
        src={src}
        alt={`第 ${page.page_index + 1} 页`}
        width={natW}
        height={natH}
        loading="lazy"
        decoding="async"
        onLoad={(e) => {
          const img = e.currentTarget;
          if (img.naturalWidth > 0 && img.naturalHeight > 0 && (img.naturalWidth !== natW || img.naturalHeight !== natH)) {
            setNat({ w: img.naturalWidth, h: img.naturalHeight });
          }
        }}
        className="block h-auto w-full select-none pointer-events-none"
      />
      {showTranslated && scale > 0 && regions.length > 0 && (
        <div
          style={{ width: natW, height: natH, transform: `scale(${scale})`, transformOrigin: '0 0' }}
          className="pointer-events-none absolute top-0 left-0"
        >
          <PageTextCanvasLayer regions={regions} pageW={natW} pageH={natH} fonts={fonts} visible />
        </div>
      )}
      {issues.filter((m) => m.state === 'open' && m.pos_x !== null && m.pos_y !== null).map((m, idx) => (
        <span
          key={m.id}
          title={m.note}
          style={{ left: `${(m.pos_x ?? 0) * 100}%`, top: `${(m.pos_y ?? 0) * 100}%` }}
          className="pointer-events-none absolute -translate-x-1/2 -translate-y-1/2 flex h-5 w-5 items-center justify-center rounded-full border border-white bg-rose-600/90 text-[10px] font-bold text-white shadow"
        >
          {idx + 1}
        </span>
      ))}
    </div>
  );
});

interface ReaderPageViewProps {
  pages: PageItem[];
  pageIdx: number;
  state: ReadingStateItem;
  coverSingle: boolean;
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

export function ReaderPageView(props: ReaderPageViewProps) {
  const {
    pages, pageIdx, state, coverSingle, regionsMap, issues, fonts, showTranslated,
    pinMode, onEnsureRegions, onPinAt, onScrollMemory,
  } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const restoredForBookRef = useRef<string | null>(null);
  const restoringUntilRef = useRef(0);
  const debounceRef = useRef<number | null>(null);

  const issuesByPage = useMemo(() => {
    const map = new Map<string, IssueMarkerItem[]>();
    for (const m of issues) {
      const list = map.get(m.page_id);
      if (list) list.push(m);
      else map.set(m.page_id, [m]);
    }
    return map;
  }, [issues]);

  useEffect(() => {
    return () => {
      if (debounceRef.current) {
        window.clearTimeout(debounceRef.current);
        debounceRef.current = null;
      }
    };
  }, [state.book_id, state.layout_mode]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip' || pages.length === 0) {
      restoredForBookRef.current = null;
      return;
    }
    const key = `${state.book_id}:strip`;
    if (restoredForBookRef.current === key) return;
    restoredForBookRef.current = key;
    restoringUntilRef.current = Date.now() + 350;
    const applyRestore = () => {
      const box = scrollRef.current;
      if (!box) return;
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
    };
    const raf1 = requestAnimationFrame(() => {
      applyRestore();
      requestAnimationFrame(applyRestore);
    });
    return () => cancelAnimationFrame(raf1);
  }, [state.book_id, state.layout_mode, pages.length, state.scroll_offset_y, state.current_page_index]);

  const handleStripScroll = () => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip' || Date.now() < restoringUntilRef.current) return;
    if (debounceRef.current) window.clearTimeout(debounceRef.current);
    debounceRef.current = window.setTimeout(() => {
      const box = scrollRef.current;
      if (!box) return;
      const y = box.scrollTop;
      let visIdx = pageIdx;
      const children = box.querySelectorAll<HTMLElement>('[data-page-idx]');
      for (const child of children) {
        if (child.offsetTop + child.offsetHeight * 0.4 >= y) {
          visIdx = Number(child.dataset.pageIdx ?? pageIdx);
          break;
        }
      }
      onScrollMemory(y, visIdx);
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
