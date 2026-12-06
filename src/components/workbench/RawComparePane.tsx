import { useEffect, useRef } from 'react';
import { cn } from '@/lib/utils';

interface RawComparePaneProps {
  imageSrc: string;
  natW: number;
  natH: number;
  vp: { zoom: number; tx: number; ty: number };
  spaceDown: boolean;
  onPanDelta: (nextTx: number, nextTy: number) => void;
  onWheelZoom: (rect: DOMRect, clientX: number, clientY: number, deltaY: number) => void;
}

/** 双图对照模式下的只读原图面板：与译图主画布共享同一视口，支持滚轮缩放与空格/中键同步平移 */
export function RawComparePane({
  imageSrc,
  natW,
  natH,
  vp,
  spaceDown,
  onPanDelta,
  onWheelZoom,
}: RawComparePaneProps) {
  const paneRef = useRef<HTMLDivElement>(null);
  const panStartRef = useRef<{ sx: number; sy: number; tx: number; ty: number } | null>(null);
  const wheelRef = useRef(onWheelZoom);
  wheelRef.current = onWheelZoom;

  useEffect(() => {
    const el = paneRef.current;
    if (!el) return;
    const onWheel = (ev: WheelEvent) => {
      ev.preventDefault();
      wheelRef.current(el.getBoundingClientRect(), ev.clientX, ev.clientY, ev.deltaY);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  return (
    <div
      ref={paneRef}
      onPointerDown={(ev) => {
        if (ev.button === 1 || (ev.button === 0 && spaceDown)) {
          ev.preventDefault();
          ev.currentTarget.setPointerCapture(ev.pointerId);
          panStartRef.current = { sx: ev.clientX, sy: ev.clientY, tx: vp.tx, ty: vp.ty };
        }
      }}
      onPointerMove={(ev) => {
        const p = panStartRef.current;
        if (!p) return;
        onPanDelta(p.tx + (ev.clientX - p.sx), p.ty + (ev.clientY - p.sy));
      }}
      onPointerUp={(ev) => {
        panStartRef.current = null;
        if (ev.currentTarget.hasPointerCapture(ev.pointerId)) {
          ev.currentTarget.releasePointerCapture(ev.pointerId);
        }
      }}
      onPointerCancel={(ev) => {
        panStartRef.current = null;
        if (ev.currentTarget.hasPointerCapture(ev.pointerId)) {
          ev.currentTarget.releasePointerCapture(ev.pointerId);
        }
      }}
      className={cn(
        'relative min-h-0 flex-1 overflow-hidden rounded-lg border border-[var(--border)] bg-slate-900/10 select-none touch-none',
        spaceDown ? 'cursor-grab' : 'cursor-default',
      )}
    >
      <span className="pointer-events-none absolute left-2 top-2 z-10 rounded bg-slate-900/70 px-2 py-0.5 text-[11px] font-medium text-white">
        原图参照（只读 · 同步缩放）
      </span>
      <div
        style={{
          width: natW,
          height: natH,
          transform: `translate3d(${vp.tx}px, ${vp.ty}px, 0) scale(${vp.zoom})`,
          transformOrigin: '0 0',
          willChange: 'transform',
        }}
        className="relative shadow-lg"
      >
        <img src={imageSrc} alt="原图对照" draggable={false} className="block h-full w-full pointer-events-none" />
      </div>
    </div>
  );
}
