import { memo, useEffect, useRef, useState } from 'react';
import { drawPageRegionsOnCanvas, preloadRegionFonts } from '@/lib/textTypesetter';
import { DEFAULT_TYPESET_POLICY, type TypesetPolicy } from '@/lib/typesetPolicy';
import type { FontItem, RegionItem } from '@/lib/types';

interface PageTextCanvasLayerProps {
  regions: RegionItem[];
  pageW: number;
  pageH: number;
  fonts: FontItem[];
  visible: boolean;
  typesetPolicy?: TypesetPolicy;
}

const MAX_CANVAS_PIXELS = 16_000_000;

/** 统一 Canvas 译文排版叠加层（支持高分屏 DPR 锐利渲染，与导出共享唯一排版真源） */
export const PageTextCanvasLayer = memo(function PageTextCanvasLayer({
  regions,
  pageW,
  pageH,
  fonts,
  visible,
  typesetPolicy = DEFAULT_TYPESET_POLICY,
}: PageTextCanvasLayerProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [fontVer, setFontVer] = useState(0);

  const safeW = Math.max(1, pageW);
  const safeH = Math.max(1, pageH);
  const rawDpr = typeof window !== 'undefined' ? Math.min(window.devicePixelRatio || 1, 2) : 1;
  const maxScale = Math.sqrt(MAX_CANVAS_PIXELS / Math.max(1, safeW * safeH));
  const renderScale = Math.min(rawDpr, maxScale, 16384 / Math.max(safeW, safeH));

  useEffect(() => {
    if (!visible || regions.length === 0) return;
    let alive = true;
    void preloadRegionFonts(regions, fonts, false, typesetPolicy).then(() => {
      if (alive) setFontVer((v) => v + 1);
    });
    return () => {
      alive = false;
    };
  }, [regions, fonts, visible, typesetPolicy]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(canvas.width / safeW, 0, 0, canvas.height / safeH, 0, 0);
    ctx.clearRect(0, 0, safeW, safeH);
    if (!visible || regions.length === 0) return;
    drawPageRegionsOnCanvas(ctx, regions, safeW, safeH, fonts, undefined, typesetPolicy);
  }, [regions, safeW, safeH, renderScale, fonts, visible, fontVer, typesetPolicy]);

  if (!visible || regions.length === 0) {
    return null;
  }

  return (
    <canvas
      ref={canvasRef}
      width={Math.max(1, Math.round(safeW * renderScale))}
      height={Math.max(1, Math.round(safeH * renderScale))}
      style={{ width: safeW, height: safeH }}
      className="pointer-events-none absolute top-0 left-0 select-none"
    />
  );
});
