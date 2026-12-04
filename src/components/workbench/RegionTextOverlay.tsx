import { useMemo } from 'react';
import { resolveRegionFontFamily } from '@/lib/fontLoader';
import type { FontItem, RegionItem } from '@/lib/types';

interface RegionTextOverlayProps {
  region: RegionItem;
  pageW: number;
  pageH: number;
  fonts: FontItem[];
  visible: boolean;
}

/** 统一气泡译文排版层（供工作台精修预览与后续所见即所得光栅化导出复用） */
export function RegionTextOverlay({
  region,
  pageW,
  pageH,
  fonts,
  visible,
}: RegionTextOverlayProps) {
  const fontFamily = useMemo(
    () => resolveRegionFontFamily(region.font_family, fonts),
    [region.font_family, fonts],
  );

  if (!visible || !region.translated_text.trim()) {
    return null;
  }

  const fontSizePx = region.font_size ?? Math.max(14, Math.min(pageW, pageH) * 0.022);
  const isVertical = region.writing_mode === 'vertical';
  const strokeWidth = region.stroke_color && region.stroke_width > 0 ? region.stroke_width * 2 : 0;

  return (
    <div
      style={{
        position: 'absolute',
        left: `${region.bbox_x * 100}%`,
        top: `${region.bbox_y * 100}%`,
        width: `${region.bbox_w * 100}%`,
        height: `${region.bbox_h * 100}%`,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        overflow: 'visible',
        pointerEvents: 'none',
        transform: region.rotation ? `rotate(${region.rotation}deg)` : undefined,
        transformOrigin: 'center center',
      }}
    >
      <div
        style={{
          fontFamily,
          fontSize: `${fontSizePx}px`,
          lineHeight: region.line_height,
          letterSpacing: `${region.letter_spacing}em`,
          writingMode: isVertical ? 'vertical-rl' : 'horizontal-tb',
          textOrientation: isVertical ? 'mixed' : undefined,
          textAlign: region.text_align as 'start' | 'center' | 'end',
          color: region.text_color || '#000000',
          WebkitTextStroke: strokeWidth > 0 ? `${strokeWidth}px ${region.stroke_color}` : undefined,
          paintOrder: strokeWidth > 0 ? 'stroke fill' : undefined,
          whiteSpace: 'pre-wrap',
          wordBreak: 'break-word',
          userSelect: 'none',
          maxWidth: '100%',
          maxHeight: '100%',
        }}
      >
        {region.translated_text}
      </div>
    </div>
  );
}
