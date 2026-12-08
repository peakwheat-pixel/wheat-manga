import type { BrushStrokePoint } from '@/lib/types';

export type HandleDir = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w';

export const RESIZE_HANDLES: { dir: HandleDir; cls: string; cursor: string }[] = [
  { dir: 'nw', cls: '-left-1 -top-1', cursor: 'nwse-resize' },
  { dir: 'n', cls: 'left-1/2 -top-1 -translate-x-1/2', cursor: 'ns-resize' },
  { dir: 'ne', cls: '-right-1 -top-1', cursor: 'nesw-resize' },
  { dir: 'e', cls: '-right-1 top-1/2 -translate-y-1/2', cursor: 'ew-resize' },
  { dir: 'se', cls: '-right-1 -bottom-1', cursor: 'nwse-resize' },
  { dir: 's', cls: 'left-1/2 -bottom-1 -translate-x-1/2', cursor: 'ns-resize' },
  { dir: 'sw', cls: '-left-1 -bottom-1', cursor: 'nesw-resize' },
  { dir: 'w', cls: '-left-1 top-1/2 -translate-y-1/2', cursor: 'ew-resize' },
];

export type DragSession =
  | { kind: 'pan'; startX: number; startY: number; origTx: number; origTy: number }
  | { kind: 'draw'; sx: number; sy: number; cx: number; cy: number }
  | { kind: 'brush'; points: BrushStrokePoint[] }
  | { kind: 'move'; id: string; startX: number; startY: number; orig: [number, number, number, number] }
  | { kind: 'resize'; id: string; dir: HandleDir; startX: number; startY: number; orig: [number, number, number, number] };

export function clampNum(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

export function computeResizedBox(
  orig: [number, number, number, number],
  dir: HandleDir,
  dx: number,
  dy: number,
): [number, number, number, number] {
  let [x1, y1, w, h] = orig;
  let x2 = x1 + w;
  let y2 = y1 + h;
  if (dir.includes('w')) x1 = clampNum(x1 + dx, 0, x2 - 0.015);
  if (dir.includes('e')) x2 = clampNum(x2 + dx, x1 + 0.015, 1);
  if (dir.includes('n')) y1 = clampNum(y1 + dy, 0, y2 - 0.015);
  if (dir.includes('s')) y2 = clampNum(y2 + dy, y1 + 0.015, 1);
  return [x1, y1, x2 - x1, y2 - y1];
}

/** 按归一化增量微调气泡框坐标并钳制在页面 [0, 1] 内（保持宽高不变） */
export function nudgeRegionBox(
  box: [number, number, number, number],
  dx: number,
  dy: number,
): [number, number, number, number] {
  const [x, y, w, h] = box;
  return [clampNum(x + dx, 0, Math.max(0, 1 - w)), clampNum(y + dy, 0, Math.max(0, 1 - h)), w, h];
}
