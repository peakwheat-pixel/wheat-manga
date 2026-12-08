import { useMemo, useRef, useState } from 'react';
import {
  clampNum,
  computeResizedBox,
  type DragSession,
  type HandleDir,
} from '@/components/workbench/canvasGeometry';
import type { BrushStrokePoint, RegionItem, WorkbenchToolMode } from '@/lib/types';

interface UseCanvasStageDragOptions {
  viewportRef: React.RefObject<HTMLDivElement | null>;
  natW: number;
  natH: number;
  vp: { zoom: number; tx: number; ty: number };
  setVp: React.Dispatch<React.SetStateAction<{ zoom: number; tx: number; ty: number }>>;
  vpRef: React.RefObject<{ zoom: number; tx: number; ty: number }>;
  spaceDown: boolean;
  toNorm: (clientX: number, clientY: number) => [number, number];
  regions: RegionItem[];
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  selectedRegionIds: string[];
  editDisabled: boolean;
  isBrush: boolean;
  onSelectRegions: (ids: string[]) => void;
  onCommitRegionBox: (id: string, bbox: [number, number, number, number]) => void;
  onCreateRegionBox: (bbox: [number, number, number, number]) => void;
  onCommitBrushStroke: (points: BrushStrokePoint[], radiusNorm: number) => void;
  onPinIssueAt: (nx: number, ny: number) => void;
  onManualViewport?: () => void;
}

export function useCanvasStageDrag(opts: UseCanvasStageDragOptions) {
  const {
    viewportRef, natW, natH, vp, setVp, vpRef, spaceDown, toNorm, regions, toolMode,
    brushRadiusNorm, selectedRegionIds, editDisabled, isBrush, onSelectRegions,
    onCommitRegionBox, onCreateRegionBox, onCommitBrushStroke, onPinIssueAt, onManualViewport,
  } = opts;

  const dragRef = useRef<DragSession | null>(null);
  const [draftBox, setDraftBox] = useState<{ id: string; box: [number, number, number, number] } | null>(null);
  const [drawBox, setDrawBox] = useState<[number, number, number, number] | null>(null);
  const [brushStroke, setBrushStroke] = useState<BrushStrokePoint[] | null>(null);
  const [hoverNorm, setHoverNorm] = useState<BrushStrokePoint | null>(null);

  const effectiveRegions = useMemo(() => {
    if (!draftBox) return regions;
    return regions.map((r) =>
      r.id === draftBox.id
        ? { ...r, bbox_x: draftBox.box[0], bbox_y: draftBox.box[1], bbox_w: draftBox.box[2], bbox_h: draftBox.box[3] }
        : r,
    );
  }, [regions, draftBox]);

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
      onManualViewport?.();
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
      if (Math.hypot((nx - last.x) * natW, (ny - last.y) * natH) >= 1.5) {
        d.points.push({ x: nx, y: ny });
        setBrushStroke([...d.points]);
      }
      return;
    }
    const dx = (ev.clientX - d.startX) / (natW * vpRef.current.zoom);
    const dy = (ev.clientY - d.startY) / (natH * vpRef.current.zoom);
    if (d.kind === 'move') {
      setDraftBox({
        id: d.id,
        box: [clampNum(d.orig[0] + dx, 0, 1 - d.orig[2]), clampNum(d.orig[1] + dy, 0, 1 - d.orig[3]), d.orig[2], d.orig[3]],
      });
    } else if (d.kind === 'resize') {
      setDraftBox({ id: d.id, box: computeResizedBox(d.orig, d.dir, dx, dy) });
    }
  };

  const onStagePointerUp = (ev: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    dragRef.current = null;
    if (ev.currentTarget.hasPointerCapture(ev.pointerId)) ev.currentTarget.releasePointerCapture(ev.pointerId);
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
      if (Math.abs(bx - d.orig[0]) + Math.abs(by - d.orig[1]) + Math.abs(bw - d.orig[2]) + Math.abs(bh - d.orig[3]) > 1e-4) {
        onCommitRegionBox(d.id, [bx, by, bw, bh]);
      }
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

  return {
    effectiveRegions, draftBox, drawBox, brushStroke, hoverNorm, setHoverNorm,
    onStagePointerDown, onStagePointerMove, onStagePointerUp, startRegionDrag,
  };
}
