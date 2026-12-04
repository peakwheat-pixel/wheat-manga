import { useEffect, useRef, useState } from 'react';
import { RegionTextOverlay } from '@/components/workbench/RegionTextOverlay';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { FontItem, IssueMarkerItem, PageItem, ReadingStateItem, RegionItem } from '@/lib/types';

interface ReaderPageSurfaceProps {
  page: PageItem;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  showTranslated: boolean;
  pinMode: boolean;
  className?: string;
  onVisible?: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
}

function ReaderPageSurface({
  page, regions, issues, fonts, showTranslated, pinMode, className, onVisible, onPinAt,
}: ReaderPageSurfaceProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [nat, setNat] = useState({ w: page.width || 800, h: page.height || 1200 });
  const [dispW, setDispW] = useState(0);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    onVisible?.(page.id);
    const updateW = () => setDispW(el.clientWidth);
    updateW();
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateW) : null;
    ro?.observe(el);
    return () => ro?.disconnect();
  }, [page.id]);

  const natW = nat.w || page.width || 800;
  const natH = nat.h || page.height || 1200;
  const scale = dispW > 0 ? dispW / natW : 1;
  const src = showTranslated ? nmPageCleanUrl(page.id, page.updated_at) : nmPageRawUrl(page.id);

  return (
    <div
      ref={wrapRef}
      data-page-idx={page.page_index}
      onClick={(ev) => {
        if (!pinMode) return;
        const rect = ev.currentTarget.getBoundingClientRect();
        const nx = Math.max(0, Math.min(1, (ev.clientX - rect.left) / rect.width));
        const ny = Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height));
        onPinAt(page.id, page.page_index, nx, ny);
      }}
      className={`relative overflow-hidden shadow-xl ${pinMode ? 'cursor-crosshair ring-2 ring-rose-500/70' : ''} ${className ?? ''}`}
    >
      <img
        src={src}
        alt={`第 ${page.page_index + 1} 页`}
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
      {showTranslated && regions.length > 0 && (
        <div
          style={{
            width: natW,
            height: natH,
            transform: `scale(${scale})`,
            transformOrigin: '0 0',
          }}
          className="pointer-events-none absolute top-0 left-0"
        >
          {regions.map((r) => (
            <RegionTextOverlay key={r.id} region={r} pageW={natW} pageH={natH} fonts={fonts} visible />
          ))}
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
}

interface ReaderPageViewProps {
  pages: PageItem[];
  pageIdx: number;
  state: ReadingStateItem;
  regionsMap: Record<string, RegionItem[]>;
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  showTranslated: boolean;
  pinMode: boolean;
  onEnsureRegions: (pageId: string) => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
  onScrollMemory: (scrollY: number, currentPageIdx: number) => void;
}

export function ReaderPageView(props: ReaderPageViewProps) {
  const {
    pages, pageIdx, state, regionsMap, issues, fonts, showTranslated,
    pinMode, onEnsureRegions, onPinAt, onScrollMemory,
  } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const restoredForBookRef = useRef<string | null>(null);
  const debounceRef = useRef<number | null>(null);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip') {
      restoredForBookRef.current = null;
      return;
    }
    const key = `${state.book_id}:strip`;
    if (restoredForBookRef.current !== key) {
      restoredForBookRef.current = key;
      requestAnimationFrame(() => {
        if (scrollRef.current && state.scroll_offset_y > 0) {
          scrollRef.current.scrollTop = state.scroll_offset_y;
        }
      });
    }
  }, [state.book_id, state.layout_mode, pages.length]);

  const handleStripScroll = () => {
    const el = scrollRef.current;
    if (!el || state.layout_mode !== 'strip') return;
    if (debounceRef.current) window.clearTimeout(debounceRef.current);
    debounceRef.current = window.setTimeout(() => {
      const y = el.scrollTop;
      let visIdx = pageIdx;
      const children = el.querySelectorAll<HTMLElement>('[data-page-idx]');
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
              regions={regionsMap[p.id] ?? []}
              issues={issues.filter((i) => i.page_id === p.id)}
              fonts={fonts}
              showTranslated={showTranslated}
              pinMode={pinMode}
              className="w-full"
              onVisible={onEnsureRegions}
              onPinAt={onPinAt}
            />
          ))}
        </div>
      </div>
    );
  }

  const p1 = pages[pageIdx];
  const p2 = state.layout_mode === 'double' ? pages[pageIdx + 1] ?? null : null;
  const spread = p2 ? (state.read_direction === 'rtl' ? [p2, p1] : [p1, p2]) : [p1];

  return (
    <div className="flex flex-1 items-center justify-center overflow-auto rounded-xl bg-slate-950 p-4">
      <div className={`flex items-center justify-center gap-3 ${spread.length === 2 ? 'w-full max-w-6xl' : 'w-full max-w-2xl'}`}>
        {spread.map((p) => (
          <ReaderPageSurface
            key={p.id}
            page={p}
            regions={regionsMap[p.id] ?? []}
            issues={issues.filter((i) => i.page_id === p.id)}
            fonts={fonts}
            showTranslated={showTranslated}
            pinMode={pinMode}
            className={spread.length === 2 ? 'w-1/2' : 'w-full'}
            onVisible={onEnsureRegions}
            onPinAt={onPinAt}
          />
        ))}
      </div>
    </div>
  );
}
