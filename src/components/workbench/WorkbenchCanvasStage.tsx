import { useMemo, useRef, useState } from 'react';
import { Lock } from 'lucide-react';
import { BrushOverlaySvg } from '@/components/workbench/BrushOverlaySvg';
import {
  clampNum,
  computeResizedBox,
  RESIZE_HANDLES,
  type DragSession,
  type HandleDir,
} from '@/components/workbench/canvasGeometry';
import { PageTextCanvasLayer } from '@/components/workbench/PageTextCanvasLayer';
import type { BrushStrokePoint, FontItem, IssueMarkerItem, RegionItem, WorkbenchToolMode } from '@/lib/types';
import { currentActivity } from '@/lib/workbenchActivity';
import { cn } from '@/lib/utils';

interface WorkbenchCanvasStageProps {
  viewportRef: React.RefObject<HTMLDivElement | null>;
  natW: number;
  natH: number;
  setNatSize: (size: { w: number; h: number }) => void;
  vp: { zoom: number; tx: number; ty: number };
  setVp: React.Dispatch<React.SetStateAction<{ zoom: number; tx: number; ty: number }>>;
  vpRef: React.RefObject<{ zoom: number; tx: number; ty: number }>;
  spaceDown: boolean;
  toNorm: (clientX: number, clientY: number) => [number, number];
  imageSrc: string;
  regions: RegionItem[];
  issues: IssueMarkerItem[];
  fonts: FontItem[];
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  selectedRegionIds: string[];
  focusedIssueId: string | null;
  pageLocked: boolean;
  running: boolean;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
  onCommitBrushStroke: (points: BrushStrokePoint[], radiusNorm: number) => void;
  onPinIssueAt: (nx: number, ny: number) => void;
  onFocusIssue: (issue: IssueMarkerItem) => void;
  onContextMenuAt: (clientX: number, clientY: number, nx: number, ny: number, region: RegionItem | null) => void;
}

export function WorkbenchCanvasStage(props: WorkbenchCanvasStageProps) {
  const {
    viewportRef, natW, natH, setNatSize, vp, setVp, vpRef, spaceDown, toNorm,
    imageSrc, regions, issues, fonts, toolMode, brushRadiusNorm,
    selectedRegionIds, focusedIssueId, pageLocked, running, showText,
    showBoxes, showIssues, onSelectRegions, onCommitRegionBox, onCreateRegionBox,
    onCommitBrushStroke, onPinIssueAt, onFocusIssue, onContextMenuAt,
  } = props;

  const dragRef = useRef<DragSession | null>(null);
  const [draftBox, setDraftBox] = useState<{ id: string; box: [number, number, number, number] } | null>(null);
  const [drawBox, setDrawBox] = useState<[number, number, number, number] | null>(null);
  const [brushStroke, setBrushStroke] = useState<BrushStrokePoint[] | null>(null);
  const [hoverNorm, setHoverNorm] = useState<BrushStrokePoint | null>(null);
  const editDisabled = pageLocked || running;
  const isBrush = toolMode === 'restore_brush' || toolMode === 'inpaint_brush';

  const effectiveRegions = useMemo(() => {
    if (!draftBox) return regions;
    return regions.map((r) =>
      r.id === draftBox.id
        ? { ...r, bbox_x: draftBox.box[0], bbox_y: draftBox.box[1], bbox_w: draftBox.box[2], bbox_h: draftBox.box[3] }
        : r,
    );
  }, [regions, draftBox]);

  const brushRadiusPx = Math.max(2, brushRadiusNorm * Math.max(natW, natH));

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
    if (toolMode === 'draw' && !editDisabled) {
      ev.currentTarget.setPointerCapture(ev.pointerId);
      dragRef.current = { kind: 'draw', sx: nx, sy: ny, cx: nx, cy: ny };
      setDrawBox([nx, ny, 0, 0]);
      return;
    }
    if (isBrush && !editDisabled) {
      ev.currentTarget.setPointerCapture(ev.pointerId);
      const pts: BrushStrokePoint[] = [{ x: nx, y: ny }];
      dragRef.current = { kind: 'brush', points: pts };
      setBrushStroke(pts);
      return;
    }
    onSelectRegions([]);
  };

  const onStagePointerMove = (ev: React.PointerEvent<HTMLDivElement>) => {
    if (isBrush && !spaceDown && !editDisabled) {
      const [hx, hy] = toNorm(ev.clientX, ev.clientY);
      setHoverNorm({ x: hx, y: hy });
    } else if (hoverNorm) {
      setHoverNorm(null);
    }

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
    if (d.kind === 'brush') {
      const [nx, ny] = toNorm(ev.clientX, ev.clientY);
      const last = d.points[d.points.length - 1];
      const step = Math.hypot((nx - last.x) * natW, (ny - last.y) * natH);
      if (step >= 1.5) {
        d.points.push({ x: nx, y: ny });
        setBrushStroke([...d.points]);
      }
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
    if (d.kind === 'brush') {
      const points = d.points;
      setBrushStroke(null);
      if (points.length > 0) onCommitBrushStroke(points, brushRadiusNorm);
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
    if (editDisabled || r.region_locked) return;
    viewportRef.current?.setPointerCapture(ev.pointerId);
    const orig: [number, number, number, number] = [r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h];
    dragRef.current = dir
      ? { kind: 'resize', id: r.id, dir, startX: ev.clientX, startY: ev.clientY, orig }
      : { kind: 'move', id: r.id, startX: ev.clientX, startY: ev.clientY, orig };
  };

  const cursorClass = spaceDown
    ? 'cursor-grab'
    : isBrush && !editDisabled
      ? 'cursor-none'
      : toolMode === 'draw' || toolMode === 'issue'
        ? 'cursor-crosshair'
        : 'cursor-default';

  return (
    <div
      ref={viewportRef}
      onPointerDownCapture={(ev) => {
        const field = document.activeElement;
        if (field instanceof HTMLElement && field.matches('textarea, input, select')) field.blur();
        if (currentActivity() === 'saving') ev.stopPropagation();
      }}
      onPointerDown={onStagePointerDown}
      onPointerMove={onStagePointerMove}
      onPointerUp={onStagePointerUp}
      onPointerCancel={onStagePointerUp}
      onPointerLeave={() => setHoverNorm(null)}
      onContextMenu={(ev) => {
        ev.preventDefault();
        const [nx, ny] = toNorm(ev.clientX, ev.clientY);
        const hit = regions.find((r) => nx >= r.bbox_x && nx <= r.bbox_x + r.bbox_w && ny >= r.bbox_y && ny <= r.bbox_y + r.bbox_h) ?? null;
        if (hit && !selectedRegionIds.includes(hit.id)) onSelectRegions([hit.id]);
        onContextMenuAt(ev.clientX, ev.clientY, nx, ny, hit);
      }}
      className={cn('relative min-h-0 flex-1 overflow-hidden rounded-lg bg-slate-900/10 select-none touch-none', cursorClass)}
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
        <PageTextCanvasLayer regions={effectiveRegions} pageW={natW} pageH={natH} fonts={fonts} visible={showText} />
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
                isBrush ? 'pointer-events-none' : (!editDisabled && !r.region_locked && toolMode === 'select' ? 'cursor-move' : 'cursor-pointer'),
              )}
            >
              <span className={cn('inline-flex items-center gap-0.5 px-1 text-[11px] font-bold text-white', sel ? 'bg-amber-500' : 'bg-blue-600')}>
                #{idx + 1}
                {(r.translation_locked || r.inpaint_locked || r.region_locked) && <Lock className="h-2.5 w-2.5" />}
              </span>
              {sel && selectedRegionIds.length === 1 && !editDisabled && !r.region_locked && toolMode === 'select' &&
                RESIZE_HANDLES.map((h) => (
                  <span key={h.dir} onPointerDown={(e) => startRegionDrag(e, r, h.dir)} style={{ cursor: h.cursor }} className={cn('absolute h-2.5 w-2.5 rounded-xs border border-white bg-amber-500 shadow', h.cls)} />
                ))}
            </div>
          );
        })}
        {drawBox && (
          <div style={{ left: `${drawBox[0] * 100}%`, top: `${drawBox[1] * 100}%`, width: `${drawBox[2] * 100}%`, height: `${drawBox[3] * 100}%` }} className="pointer-events-none absolute border-2 border-dashed border-emerald-500 bg-emerald-400/15" />
        )}
        <BrushOverlaySvg
          natW={natW}
          natH={natH}
          zoom={vp.zoom}
          brushRadiusPx={brushRadiusPx}
          brushStroke={brushStroke}
          hoverNorm={hoverNorm}
          showCursor={isBrush && !editDisabled}
          variant={toolMode === 'inpaint_brush' ? 'inpaint' : 'restore'}
        />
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
