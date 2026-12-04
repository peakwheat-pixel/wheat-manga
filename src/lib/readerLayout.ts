import type { ReadingStateItem } from './types';

/** 安全归一化页码索引（兜底非整数/负数/越界） */
export function clampPageIndex(rawIdx: number, totalPages: number): number {
  if (totalPages <= 0 || !Number.isFinite(rawIdx)) return 0;
  return Math.min(Math.max(Math.floor(rawIdx), 0), totalPages - 1);
}

/** 计算双页对开模式当前可见页面索引集合（支持封面单独成页与奇偶对齐） */
export function getDoubleSpreadIndices(
  pageIdx: number,
  totalPages: number,
  coverSingle = true,
): number[] {
  if (totalPages <= 0) return [];
  const clamped = clampPageIndex(pageIdx, totalPages);
  if (coverSingle) {
    if (clamped === 0) return [0];
    const start = clamped % 2 === 1 ? clamped : clamped - 1;
    return start + 1 < totalPages ? [start, start + 1] : [start];
  }
  const start = clamped % 2 === 0 ? clamped : clamped - 1;
  return start + 1 < totalPages ? [start, start + 1] : [start];
}

/** 计算单页/双页翻页后的目标页码索引 */
export function stepSpreadIndex(
  pageIdx: number,
  delta: number,
  totalPages: number,
  layoutMode: ReadingStateItem['layout_mode'],
  coverSingle = true,
): number {
  if (totalPages <= 0) return 0;
  const cur = clampPageIndex(pageIdx, totalPages);
  if (layoutMode !== 'double') {
    return clampPageIndex(cur + delta, totalPages);
  }
  const spread = getDoubleSpreadIndices(cur, totalPages, coverSingle);
  const first = spread[0] ?? cur;
  if (delta > 0) {
    if (coverSingle && first === 0) return totalPages > 1 ? 1 : 0;
    const next = first + 2 * delta;
    return next < totalPages ? next : first;
  }
  if (delta < 0) {
    if (coverSingle && first <= 1) return 0;
    const prev = first + 2 * delta;
    if (coverSingle && prev <= 0) return 0;
    return Math.max(0, prev);
  }
  return first;
}

export function canStepSpread(
  pageIdx: number,
  delta: number,
  totalPages: number,
  layoutMode: ReadingStateItem['layout_mode'],
  coverSingle = true,
): boolean {
  if (totalPages <= 0) return false;
  const cur = clampPageIndex(pageIdx, totalPages);
  const next = stepSpreadIndex(cur, delta, totalPages, layoutMode, coverSingle);
  if (layoutMode !== 'double') return next !== cur;
  const curStart = getDoubleSpreadIndices(cur, totalPages, coverSingle)[0] ?? cur;
  const nextStart = getDoubleSpreadIndices(next, totalPages, coverSingle)[0] ?? next;
  return nextStart !== curStart;
}
