import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from 'react';

export interface VirtualWindow {
  start: number;
  end: number;
  padTop: number;
  padBottom: number;
}

/** 计算给定滚动视口内应挂载的切片范围与上下留白，支持变高条目与 O(log N) 二分查找 */
export function computeVirtualWindow(
  offsets: number[],
  totalHeight: number,
  scrollTop: number,
  viewportHeight: number,
  overscan = 6,
): VirtualWindow {
  const count = offsets.length;
  if (count === 0) {
    return { start: 0, end: 0, padTop: 0, padBottom: 0 };
  }
  const safeViewport = Math.max(1, viewportHeight);
  const maxScroll = Math.max(0, totalHeight - safeViewport);
  const safeTop = Math.min(Math.max(0, scrollTop), maxScroll);
  const safeBottom = safeTop + safeViewport;

  // 二分找最后一个 offset <= safeTop 的索引
  let lo = 0;
  let hi = count - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (offsets[mid] <= safeTop) lo = mid;
    else hi = mid - 1;
  }
  const firstVisible = lo;

  // 二分找第一个 offset >= safeBottom 的索引
  lo = firstVisible;
  hi = count;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (offsets[mid] < safeBottom) lo = mid + 1;
    else hi = mid;
  }
  const lastExclusive = Math.max(firstVisible + 1, lo);

  const start = Math.max(0, firstVisible - overscan);
  const end = Math.min(count, lastExclusive + overscan);
  const padTop = offsets[start] ?? 0;
  const endBottom = end < count ? offsets[end] : totalHeight;
  const padBottom = Math.max(0, totalHeight - endBottom);
  return { start, end, padTop, padBottom };
}

export function useVirtualList(
  heights: number[],
  containerRef: RefObject<HTMLDivElement | null>,
  overscan = 6,
) {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(600);
  const rafRef = useRef<number | null>(null);

  const { offsets, totalHeight } = useMemo(() => {
    const offs = new Array<number>(heights.length);
    let acc = 0;
    for (let i = 0; i < heights.length; i += 1) {
      offs[i] = acc;
      acc += heights[i];
    }
    return { offsets: offs, totalHeight: acc };
  }, [heights]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const syncViewport = () => {
      if (el.clientHeight > 0) setViewportHeight(el.clientHeight);
    };
    syncViewport();

    const onScroll = () => {
      if (rafRef.current !== null) return;
      rafRef.current = window.requestAnimationFrame(() => {
        rafRef.current = null;
        setScrollTop(el.scrollTop);
      });
    };
    el.addEventListener('scroll', onScroll, { passive: true });

    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined') {
      ro = new ResizeObserver(syncViewport);
      ro.observe(el);
    }
    return () => {
      el.removeEventListener('scroll', onScroll);
      ro?.disconnect();
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, [containerRef]);

  useEffect(() => {
    const maxScroll = Math.max(0, totalHeight - Math.max(1, viewportHeight));
    if (scrollTop > maxScroll) {
      setScrollTop(maxScroll);
      if (containerRef.current) containerRef.current.scrollTop = maxScroll;
    }
  }, [containerRef, scrollTop, totalHeight, viewportHeight]);

  const win = useMemo(
    () => computeVirtualWindow(offsets, totalHeight, scrollTop, viewportHeight, overscan),
    [offsets, totalHeight, scrollTop, viewportHeight, overscan],
  );

  const scrollToIndex = useCallback(
    (idx: number) => {
      const el = containerRef.current;
      if (!el || idx < 0 || idx >= heights.length) return;
      const top = offsets[idx];
      const bottom = top + heights[idx];
      const viewTop = el.scrollTop;
      const viewBottom = viewTop + (el.clientHeight > 0 ? el.clientHeight : viewportHeight);
      if (top < viewTop) {
        el.scrollTop = top;
        setScrollTop(top);
      } else if (bottom > viewBottom) {
        const nextTop = Math.max(0, bottom - (el.clientHeight > 0 ? el.clientHeight : viewportHeight));
        el.scrollTop = nextTop;
        setScrollTop(nextTop);
      }
    },
    [containerRef, heights, offsets, viewportHeight],
  );

  return { ...win, totalHeight, scrollToIndex };
}
