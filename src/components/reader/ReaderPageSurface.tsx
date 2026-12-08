import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { PageTextCanvasLayer } from '@/components/workbench/PageTextCanvasLayer';
import { nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { TypesetPolicy } from '@/lib/typesetPolicy';
import type { FontItem, IssueMarkerItem, PageItem, RegionItem } from '@/lib/types';

interface ReaderPageSurfaceProps {
  page: PageItem;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  typesetPolicy?: TypesetPolicy;
  showTranslated: boolean;
  pinMode: boolean;
  lazyRegions?: boolean;
  className?: string;
  onVisible?: (pageId: string) => void;
  onImageLayout?: () => void;
  onPinAt: (pageId: string, pageIndex: number, nx: number, ny: number) => void;
}

export const ReaderPageSurface = memo(function ReaderPageSurface({
  page, regions, issues, fonts, typesetPolicy, showTranslated, pinMode, lazyRegions = false, className, onVisible, onImageLayout, onPinAt,
}: ReaderPageSurfaceProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [nat, setNat] = useState({ w: page.width || 800, h: page.height || 1200 });
  const [nearby, setNearby] = useState(!lazyRegions);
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
      setNearby(true);
      onVisible(page.id);
      return;
    }
    const io = new IntersectionObserver(
      (entries) => {
        const visible = entries.some((e) => e.isIntersecting);
        setNearby(visible);
        if (visible) onVisible(page.id);
      },
      { rootMargin: '400px 0px' },
    );
    io.observe(el);
    return () => io.disconnect();
  }, [page.id, lazyRegions, onVisible]);

  const layoutCallback = useRef(onImageLayout);
  layoutCallback.current = onImageLayout;
  const lastSize = useRef(nat);
  useLayoutEffect(() => {
    if (lastSize.current !== nat) layoutCallback.current?.();
    lastSize.current = nat;
  }, [nat]);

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
      {nearby && showTranslated && scale > 0 && regions.length > 0 && (
        <div
          style={{ width: natW, height: natH, transform: `scale(${scale})`, transformOrigin: '0 0' }}
          className="pointer-events-none absolute top-0 left-0"
        >
          <PageTextCanvasLayer regions={regions} pageW={natW} pageH={natH} fonts={fonts} typesetPolicy={typesetPolicy} visible />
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
