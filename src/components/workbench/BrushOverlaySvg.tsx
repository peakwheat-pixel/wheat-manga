import type { BrushStrokePoint } from '@/lib/types';

interface BrushOverlaySvgProps {
  natW: number;
  natH: number;
  zoom: number;
  brushRadiusPx: number;
  brushStroke: BrushStrokePoint[] | null;
  hoverNorm: BrushStrokePoint | null;
  showCursor: boolean;
  variant?: 'restore' | 'inpaint';
}

export function BrushOverlaySvg({
  natW,
  natH,
  zoom,
  brushRadiusPx,
  brushStroke,
  hoverNorm,
  showCursor,
  variant = 'restore',
}: BrushOverlaySvgProps) {
  if (!brushStroke && !(showCursor && hoverNorm)) return null;
  const strokeW = Math.max(1.5, 2 / Math.max(zoom, 0.25));
  const [fillC, lineC, curFill, edgeC] = variant === 'inpaint'
    ? ['rgba(244, 63, 94, 0.38)', 'rgba(244, 63, 94, 0.48)', 'rgba(244, 63, 94, 0.14)', '#f43f5e']
    : ['rgba(16, 185, 129, 0.38)', 'rgba(16, 185, 129, 0.48)', 'rgba(16, 185, 129, 0.14)', '#10b981'];
  return (
    <svg viewBox={`0 0 ${natW} ${natH}`} className="pointer-events-none absolute inset-0 z-20 h-full w-full">
      {brushStroke && brushStroke.length === 1 && (
        <circle
          cx={brushStroke[0].x * natW}
          cy={brushStroke[0].y * natH}
          r={brushRadiusPx}
          fill={fillC}
          stroke={edgeC}
          strokeWidth={strokeW}
        />
      )}
      {brushStroke && brushStroke.length > 1 && (
        <polyline
          fill="none"
          stroke={lineC}
          strokeWidth={brushRadiusPx * 2}
          strokeLinecap="round"
          strokeLinejoin="round"
          points={brushStroke.map((p) => `${(p.x * natW).toFixed(1)},${(p.y * natH).toFixed(1)}`).join(' ')}
        />
      )}
      {showCursor && hoverNorm && (
        <circle
          cx={hoverNorm.x * natW}
          cy={hoverNorm.y * natH}
          r={brushRadiusPx}
          fill={curFill}
          stroke={edgeC}
          strokeWidth={strokeW}
        />
      )}
    </svg>
  );
}
