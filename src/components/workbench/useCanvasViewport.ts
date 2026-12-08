import { useCallback, useEffect, useRef, useState } from 'react';
import { clampNum } from '@/components/workbench/canvasGeometry';
import type { WorkbenchCompareMode } from '@/lib/workbenchPrefs';

export type CanvasCompareMode = WorkbenchCompareMode;

/** 画布视口缩放、平移、窗口尺寸自适应与问题坐标聚焦 Hook（支持双图对照视口共享与 Alt+滚轮截获） */
export function useCanvasViewport(
  viewportRef: React.RefObject<HTMLDivElement | null>,
  pageId: string,
  pageWidth: number,
  pageHeight: number,
  focusPoint: { pageId: string; x: number; y: number; seq: number } | null,
  compareMode: CanvasCompareMode = 'single',
  onAltWheel?: (deltaY: number) => boolean,
) {
  const [natState, setNatState] = useState({ pageId, w: pageWidth || 800, h: pageHeight || 1200 });
  const [vp, setVp] = useState({ zoom: 0.6, tx: 24, ty: 16 });
  const [spaceDown, setSpaceDown] = useState(false);
  const vpRef = useRef(vp);
  const lastFocusedSeqRef = useRef<number | null>(null);
  const altWheelRef = useRef(onAltWheel);
  const autoFitRef = useRef(true);
  vpRef.current = vp;
  altWheelRef.current = onAltWheel;

  const natW = natState.pageId === pageId ? (natState.w || pageWidth || 800) : (pageWidth || 800);
  const natH = natState.pageId === pageId ? (natState.h || pageHeight || 1200) : (pageHeight || 1200);
  const natSizeRef = useRef({ w: natW, h: natH });
  natSizeRef.current = { w: natW, h: natH };

  const fitToView = useCallback((w?: number, h?: number) => {
    const el = viewportRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    const tw = w ?? natSizeRef.current.w;
    const th = h ?? natSizeRef.current.h;
    const z = clampNum(Math.min((rect.width - 32) / tw, (rect.height - 32) / th), 0.1, 3.0);
    autoFitRef.current = true;
    setVp({ zoom: z, tx: Math.max(12, (rect.width - tw * z) / 2), ty: Math.max(12, (rect.height - th * z) / 2) });
  }, [viewportRef]);

  const setNatSize = useCallback(
    (size: { w: number; h: number }) => {
      natSizeRef.current = size;
      setNatState({ pageId, w: size.w, h: size.h });
      if (autoFitRef.current) {
        requestAnimationFrame(() => fitToView(size.w, size.h));
      }
    },
    [pageId, fitToView],
  );

  const markManualViewport = useCallback(() => {
    autoFitRef.current = false;
  }, []);

  const setZoom = useCallback((nextZoom: number) => {
    const el = viewportRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const cx = rect.width / 2;
    const cy = rect.height / 2;
    const z = clampNum(nextZoom, 0.1, 5.0);
    const cur = vpRef.current;
    const ratio = z / cur.zoom;
    autoFitRef.current = false;
    setVp({ zoom: z, tx: cx - (cx - cur.tx) * ratio, ty: cy - (cy - cur.ty) * ratio });
  }, [viewportRef]);

  const applyWheelAt = useCallback((rect: DOMRect, clientX: number, clientY: number, deltaY: number) => {
    const mx = clientX - rect.left;
    const my = clientY - rect.top;
    const cur = vpRef.current;
    const z = clampNum(cur.zoom * (deltaY < 0 ? 1.12 : 0.89), 0.1, 5.0);
    const ratio = z / cur.zoom;
    autoFitRef.current = false;
    setVp({ zoom: z, tx: mx - (mx - cur.tx) * ratio, ty: my - (my - cur.ty) * ratio });
  }, []);

  const focusNormPoint = useCallback((nx: number, ny: number) => {
    const el = viewportRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const z = Math.max(vpRef.current.zoom, 1.0);
    autoFitRef.current = false;
    setVp({
      zoom: z,
      tx: rect.width / 2 - nx * natSizeRef.current.w * z,
      ty: rect.height / 2 - ny * natSizeRef.current.h * z,
    });
  }, [viewportRef]);

  useEffect(() => {
    const w = pageWidth || 800;
    const h = pageHeight || 1200;
    natSizeRef.current = { w, h };
    setNatState({ pageId, w, h });
    autoFitRef.current = true;
    fitToView(w, h);
  }, [pageId, pageWidth, pageHeight, fitToView]);

  useEffect(() => {
    autoFitRef.current = true;
    const id = requestAnimationFrame(() => fitToView());
    return () => cancelAnimationFrame(id);
  }, [compareMode, fitToView]);

  // 监听容器与窗口尺寸变化：未手动缩放平移时自动重算居中适配
  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    let rafId = 0;
    const scheduleRefit = () => {
      if (!autoFitRef.current) return;
      if (rafId) cancelAnimationFrame(rafId);
      rafId = requestAnimationFrame(() => {
        rafId = 0;
        if (autoFitRef.current) fitToView();
      });
    };
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(scheduleRefit) : null;
    ro?.observe(el);
    window.addEventListener('resize', scheduleRefit);
    return () => {
      if (rafId) cancelAnimationFrame(rafId);
      ro?.disconnect();
      window.removeEventListener('resize', scheduleRefit);
    };
  }, [viewportRef, pageId, fitToView]);

  useEffect(() => {
    if (focusPoint && focusPoint.pageId === pageId && focusPoint.seq !== lastFocusedSeqRef.current) {
      lastFocusedSeqRef.current = focusPoint.seq;
      focusNormPoint(focusPoint.x, focusPoint.y);
    }
  }, [focusPoint, pageId, focusNormPoint]);

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const t = ev.target as HTMLElement | null;
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT')) return;
      if (ev.code === 'Space') setSpaceDown(ev.type === 'keydown');
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('keyup', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('keyup', onKey);
    };
  }, []);

  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const onWheel = (ev: WheelEvent) => {
      ev.preventDefault();
      if (ev.altKey && altWheelRef.current?.(ev.deltaY)) return;
      applyWheelAt(el.getBoundingClientRect(), ev.clientX, ev.clientY, ev.deltaY);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [viewportRef, pageId, applyWheelAt]);

  const toNorm = useCallback((clientX: number, clientY: number): [number, number] => {
    const rect = viewportRef.current!.getBoundingClientRect();
    const x = (clientX - rect.left - vpRef.current.tx) / (natSizeRef.current.w * vpRef.current.zoom);
    const y = (clientY - rect.top - vpRef.current.ty) / (natSizeRef.current.h * vpRef.current.zoom);
    return [clampNum(x, 0, 1), clampNum(y, 0, 1)];
  }, [viewportRef]);

  return {
    natW, natH, setNatSize, vp, setVp, vpRef, spaceDown,
    toNorm, setZoom, fitToView, applyWheelAt, markManualViewport,
  };
}
