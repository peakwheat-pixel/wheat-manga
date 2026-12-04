import { memo, useEffect, useRef, useState } from 'react';
import { drawPageRegionsOnCanvas, preloadRegionFonts } from '@/lib/textTypesetter';
import type { FontItem, RegionItem } from '@/lib/types';

interface PageTextCanvasLayerProps {
  regions: RegionItem[];
  pageW: number;
  pageH: number;
  fonts: FontItem[];
  visible: boolean;
}

/** 统一 Canvas 译文排版叠加层（与导出光栅化共用唯一排版真源，保证所见即所得） */
export const PageTextCanvasLayer = memo(function PageTextCanvasLayer({
  regions,
  pageW,
  pageH,
  fonts,
  visible,
}: PageTextCanvasLayerProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [fontVer, setFontVer] = useState(0);

  useEffect(() => {
    if (!visible || regions.length === 0) return;
    let alive = true;
    void preloadRegionFonts(regions, fonts, false).then(() => {
      if (alive) setFontVer((v) => v + 1);
    });
    return () => {
      alive = false;
    };
  }, [regions, fonts, visible]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, pageW, pageH);
    if (!visible || regions.length === 0) return;
    drawPageRegionsOnCanvas(ctx, regions, pageW, pageH, fonts);
  }, [regions, pageW, pageH, fonts, visible, fontVer]);

  if (!visible || regions.length === 0) {
    return null;
  }

  return (
    <canvas
      ref={canvasRef}
      width={Math.max(1, Math.round(pageW))}
      height={Math.max(1, Math.round(pageH))}
      style={{ width: pageW, height: pageH }}
      className="pointer-events-none absolute top-0 left-0 select-none"
    />
  );
});
