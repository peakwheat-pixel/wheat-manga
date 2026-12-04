import { useCallback, useEffect, useRef, useState } from 'react';
import { Lock } from 'lucide-react';
import {
  clampNum,
  computeResizedBox,
  RESIZE_HANDLES,
  type DragSession,
  type HandleDir,
} from '@/components/workbench/canvasGeometry';
import { RegionTextOverlay } from '@/components/workbench/RegionTextOverlay';
import type { FontItem, IssueMarkerItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchCanvasStageProps {
  pageId: string;
  imageSrc: string;
  pageWidth: number;
  pageHeight: number;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  toolMode: WorkbenchToolMode;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  pageLocked: boolean;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
  onPinIssueAt: (nx: number, ny: number) => void;
  onFocusIssue: (issue: IssueMarkerItem) => void;
  onContextMenuAt: (clientX: number, clientY: number, nx: number, ny: number, region: RegionItem | null) => void;
  onZoomChange?: (zoom: number, actions: { setZoom: (z: number) => void; fit: () => void }) => void;
}

export function WorkbenchCanvasStage(props: WorkbenchCanvasStageProps) {
  const {
    pageId, imageSrc, pageWidth, pageHeight, regions, issues, fonts, toolMode,
    selectedRegionIds, focusedIssueId, pageLocked, showText, showBoxes, showIssues,
    onSelectRegions, onCommitRegionBox, onCreateRegionBox, onPinIssueAt,
    onFocusIssue, onContextMenuAt, onZoomChange,
  } = props;

  const viewportRef = useRef<HTMLDivElement>(null);
  const [natSize, setNatSize] = useState({ w: pageWidth || 800, h: pageHeight || 1200 });
  const [vp, setVp] = useState({ zoom: 0.6, tx: 24, ty: 16 });
  const [spaceDown, setSpaceDown] = useState(false);
  const [draftBox, setDraftBox] = useState<{ id: string; box: [number, number, number, number] } | null>(null);
  const [drawBox, setDrawBox] = useState<[number, number, number, number] | null>(null);
  const dragRef = useRef<DragSession | null>(null);
  const vpRef = useRef(vp);
  vpRef.current = vp;

  const natW = natSize.w || pageWidth || 800;
  const natH = natSize.h || pageHeight || 1200;

  const fitToView = useCallback((w = natW, h = natH) => {
    const el = viewportRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const z = clampNum(Math.min((rect.width - 32) / w, (rect.height - 32) / h), 0.1, 3.0);
    setVp({ zoom: z, tx: Math.max(12, (rect.width - w * z) / 2), ty: Math.max(12, (rect.height - h * z) / 2) });
  }, [natW, natH]);

  const setZoom = useCallback((nextZoom: number) => {
    const el = viewportRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const cx = rect.width / 2;
    const cy = rect.height / 2;
    const z = clampNum(nextZoom, 0.1, 5.0);
    const cur = vpRef.current;
    const ratio = z / cur.zoom;
    setVp({ zoom: z, tx: cx - (cx - cur.tx) * ratio, ty: cy - (cy - cur.ty) * ratio });
  }, []);

  useEffect(() => {
    onZoomChange?.(vp.zoom, { setZoom, fit: () => fitToView() });
  }, [vp.zoom, setZoom, fitToView, onZoomChange]);

  useEffect(() => {
    setNatSize({ w: pageWidth || 800, h: pageHeight || 1200 });
    setDraftBox(null);
    setDrawBox(null);
    fitToView(pageWidth || 800, pageHeight || 1200);
  }, [pageId, pageWidth, pageHeight]);

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const t = ev.target as HTMLElement | null;
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT')) return;
      if (ev.code === 'Space') setSpaceDown(ev.type === 'keydown');
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('keyup', onKey);
    return () => { window.removeEventListener('keydown', onKey); window.removeEventListener('keyup', onKey); };
  }, []);

  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const onWheel = (ev: WheelEvent) => {
      ev.preventDefault();
      const rect = el.getBoundingClientRect();
      const mx = ev.clientX - rect.left;
      const my = ev.clientY - rect.top;
      const cur = vpRef.current;
      const z = clampNum(cur.zoom * (ev.deltaY < 0 ? 1.12 : 0.89), 0.1, 5.0);
      const ratio = z / cur.zoom;
      setVp({ zoom: z, tx: mx - (mx - cur.tx) * ratio, ty: my - (my - cur.ty) * ratio });
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  const toNorm = useCallback((clientX: number, clientY: number): [number, number] => {
    const rect = viewportRef.current!.getBoundingClientRect();
    const x = (clientX - rect.left - vpRef.current.tx) / (natW * vpRef.current.zoom);
    const y = (clientY - rect.top - vpRef.current.ty) / (natH * vpRef.current.zoom);
    return [clampNum(x, 0, 1), clampNum(y, 0, 1)];
  }, [natW, natH]);

  const onStagePointerDown = (ev: React.PointerEvent<HTMLDivElement>) => {
    if (ev.button === 1 || (ev.button === 0 && spaceDown)) {
      ev.preventDefault();
      ev.currentTarget.setPointerCapture(ev.pointerId);
      dragRef.current = { kind: 'pan', startX: ev.clientX, startY: ev.clientY, origTx: vp.tx, origTy: vp.ty };
      return;
    }
    if (ev.button !== 0) return;
    const [nx, ny] = toNorm(ev.clientX, ev.clientY);
    if (toolMode === 'issue') {
      onPinIssueAt(nx, ny);
      return;
    }
    if (toolMode === 'draw' && !pageLocked) {
      ev.currentTarget.setPointerCapture(ev.pointerId);
      dragRef.current = { kind: 'draw', sx: nx, sy: ny, cx: nx, cy: ny };
      setDrawBox([nx, ny, 0, 0]);
      return;
    }
    onSelectRegions([]);
  };

  const onStagePointerMove = (ev: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (!d) return;
    if (d.kind === 'pan') {
      setVp((p) => ({ ...p, tx: d.origTx + (ev.clientX - d.startX), ty: d.origTy + (ev.clientY - d.startY) }));
      return;
    }
    if (d.kind === 'draw') {
      const [nx, ny] = toNorm(ev.clientX, ev.clientY);
      d.cx = nx;
      d.cy = ny;
      setDrawBox([Math.min(d.sx, nx), Math.min(d.sy, ny), Math.abs(nx - d.sx), Math.abs(ny - d.sy)]);
      return;
    }
    const dx = (ev.clientX - d.startX) / (natW * vpRef.current.zoom);
    const dy = (ev.clientY - d.startY) / (natH * vpRef.current.zoom);
    if (d.kind === 'move') {
      const bx = clampNum(d.orig[0] + dx, 0, 1 - d.orig[2]);
      const by = clampNum(d.orig[1] + dy, 0, 1 - d.orig[3]);
      setDraftBox({ id: d.id, box: [bx, by, d.orig[2], d.orig[3]] });
    } else if (d.kind === 'resize') {
      setDraftBox({ id: d.id, box: computeResizedBox(d.orig, d.dir, dx, dy) });
    }
  };

  const onStagePointerUp = (ev: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    dragRef.current = null;
    if (ev.currentTarget.hasPointerCapture(ev.pointerId)) {
      ev.currentTarget.releasePointerCapture(ev.pointerId);
    }
    if (!d) return;
    if (d.kind === 'draw') {
      const box = drawBox;
      setDrawBox(null);
      if (box && box[2] >= 0.01 && box[3] >= 0.01) onCreateRegionBox(box);
      return;
    }
    if ((d.kind === 'move' || d.kind === 'resize') && draftBox && draftBox.id === d.id) {
      const [bx, by, bw, bh] = draftBox.box;
      setDraftBox(null);
      const changed = Math.abs(bx - d.orig[0]) + Math.abs(by - d.orig[1]) + Math.abs(bw - d.orig[2]) + Math.abs(bh - d.orig[3]) > 1e-4;
      if (changed) onCommitRegionBox(d.id, [bx, by, bw, bh]);
    }
  };

  const startRegionDrag = (ev: React.PointerEvent, r: RegionItem, dir?: HandleDir) => {
    if (ev.button !== 0 || spaceDown || toolMode !== 'select') return;
    ev.stopPropagation();
    if (ev.shiftKey || ev.ctrlKey) {
      const next = selectedRegionIds.includes(r.id) ? selectedRegionIds.filter((id) => id !== r.id) : [...selectedRegionIds, r.id];
      onSelectRegions(next);
      return;
    }
    if (!selectedRegionIds.includes(r.id)) onSelectRegions([r.id]);
    if (pageLocked || r.region_locked) return;
    viewportRef.current?.setPointerCapture(ev.pointerId);
    const orig: [number, number, number, number] = [r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h];
    dragRef.current = dir
      ? { kind: 'resize', id: r.id, dir, startX: ev.clientX, startY: ev.clientY, orig }
      : { kind: 'move', id: r.id, startX: ev.clientX, startY: ev.clientY, orig };
  };

  return (
    <div
      ref={viewportRef}
      onPointerDown={onStagePointerDown}
      onPointerMove={onStagePointerMove}
      onPointerUp={onStagePointerUp}
      onContextMenu={(ev) => {
        ev.preventDefault();
        const [nx, ny] = toNorm(ev.clientX, ev.clientY);
        const hit = regions.find((r) => nx >= r.bbox_x && nx <= r.bbox_x + r.bbox_w && ny >= r.bbox_y && ny <= r.bbox_y + r.bbox_h) ?? null;
        if (hit && !selectedRegionIds.includes(hit.id)) onSelectRegions([hit.id]);
        onContextMenuAt(ev.clientX, ev.clientY, nx, ny, hit);
      }}
      className={cn(
        'relative flex-1 overflow-hidden rounded-lg bg-slate-900/10 select-none touch-none',
        spaceDown ? 'cursor-grab' : toolMode === 'draw' || toolMode === 'issue' ? 'cursor-crosshair' : 'cursor-default',
      )}
    >
      <div
        style={{ width: natW, height: natH, transform: `translate3d(${vp.tx}px, ${vp.ty}px, 0) scale(${vp.zoom})`, transformOrigin: '0 0', willChange: 'transform' }}
        className="relative shadow-lg"
      >
        <img
          src={imageSrc}
          alt="工作台页面"
          draggable={false}
          onLoad={(e) => {
            const img = e.currentTarget;
            if (img.naturalWidth > 0 && img.naturalHeight > 0 && (img.naturalWidth !== natW || img.naturalHeight !== natH)) {
              setNatSize({ w: img.naturalWidth, h: img.naturalHeight });
            }
          }}
          className="block h-full w-full pointer-events-none"
        />
        {regions.map((r) => {
          const eff = draftBox?.id === r.id ? { ...r, bbox_x: draftBox.box[0], bbox_y: draftBox.box[1], bbox_w: draftBox.box[2], bbox_h: draftBox.box[3] } : r;
          return <RegionTextOverlay key={`txt-${r.id}`} region={eff} pageW={natW} pageH={natH} fonts={fonts} visible={showText} />;
        })}
        {showBoxes && regions.map((r, idx) => {
          const box = draftBox?.id === r.id ? draftBox.box : [r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h];
          const sel = selectedRegionIds.includes(r.id);
          return (
            <div
              key={r.id}
              onPointerDown={(e) => startRegionDrag(e, r)}
              style={{ left: `${box[0] * 100}%`, top: `${box[1] * 100}%`, width: `${box[2] * 100}%`, height: `${box[3] * 100}%` }}
              className={cn(
                'absolute border-2 transition-colors',
                sel ? 'border-amber-500 bg-amber-400/15 z-10' : 'border-blue-500/75 bg-blue-500/10 hover:border-blue-400',
                !pageLocked && !r.region_locked && toolMode === 'select' ? 'cursor-move' : 'cursor-pointer',
              )}
            >
              <span className={cn('inline-flex items-center gap-0.5 px-1 text-[11px] font-bold text-white', sel ? 'bg-amber-500' : 'bg-blue-600')}>
                #{idx + 1}
                {(r.translation_locked || r.inpaint_locked || r.region_locked) && <Lock className="h-2.5 w-2.5" />}
              </span>
              {sel && selectedRegionIds.length === 1 && !pageLocked && !r.region_locked && toolMode === 'select' &&
                RESIZE_HANDLES.map((h) => (
                  <span
                    key={h.dir}
                    onPointerDown={(e) => startRegionDrag(e, r, h.dir)}
                    style={{ cursor: h.cursor }}
                    className={cn('absolute h-2.5 w-2.5 rounded-xs border border-white bg-amber-500 shadow', h.cls)}
                  />
                ))}
            </div>
          );
        })}
        {drawBox && (
          <div style={{ left: `${drawBox[0] * 100}%`, top: `${drawBox[1] * 100}%`, width: `${drawBox[2] * 100}%`, height: `${drawBox[3] * 100}%` }} className="pointer-events-none absolute border-2 border-dashed border-emerald-500 bg-emerald-400/15" />
        )}
        {showIssues && issues.filter((m) => m.pos_x !== null && m.pos_y !== null).map((m, i) => (
          <button
            key={m.id}
            type="button"
            title={m.note || m.kind}
            onPointerDown={(e) => e.stopPropagation()}
            onClick={(e) => { e.stopPropagation(); onFocusIssue(m); }}
            style={{ left: `${(m.pos_x ?? 0) * 100}%`, top: `${(m.pos_y ?? 0) * 100}%` }}
            className={cn(
              'absolute -translate-x-1/2 -translate-y-1/2 flex h-6 w-6 items-center justify-center rounded-full border-2 border-white text-[11px] font-bold text-white shadow cursor-pointer',
              m.state === 'resolved' ? 'bg-emerald-600' : 'bg-rose-600',
              focusedIssueId === m.id && 'ring-4 ring-amber-400 scale-110',
            )}
          >
            {i + 1}
          </button>
        ))}
      </div>
    </div>
  );
}
