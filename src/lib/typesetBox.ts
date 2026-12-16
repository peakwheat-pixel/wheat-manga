import type { RegionItem } from './types.ts';
import type { AlignMode, TypesetPolicy } from './typesetPolicy.ts';

function readAlign(raw: unknown, fallback: AlignMode): AlignMode {
  return raw === 'start' || raw === 'center' || raw === 'end' ? raw : fallback;
}

/** 计算应用全局气泡框偏移（boxPaddingPx）后的等效像素包围盒 */
export function resolveEffectiveBoxPx(
  region: Pick<RegionItem, 'bbox_x' | 'bbox_y' | 'bbox_w' | 'bbox_h' | 'region_locked'>,
  pageW: number,
  pageH: number,
  policy: TypesetPolicy,
): { bx: number; by: number; bw: number; bh: number } {
  const bx = region.bbox_x * pageW;
  const by = region.bbox_y * pageH;
  const bw = Math.max(16, region.bbox_w * pageW);
  const bh = Math.max(16, region.bbox_h * pageH);
  const pad = region.region_locked ? 0 : policy.boxPaddingPx;
  if (!pad) return { bx, by, bw, bh };

  const targetW = Math.max(16, bw + pad * 2);
  const targetH = Math.max(16, bh + pad * 2);
  const cx = bx + bw / 2;
  const cy = by + bh / 2;
  const nx = Math.max(0, Math.min(Math.max(0, pageW - 16), cx - targetW / 2));
  const ny = Math.max(0, Math.min(Math.max(0, pageH - 16), cy - targetH / 2));
  return {
    bx: nx,
    by: ny,
    bw: Math.max(16, Math.min(pageW - nx, targetW)),
    bh: Math.max(16, Math.min(pageH - ny, targetH)),
  };
}

export function resolveEffectiveWritingMode(
  region: Pick<RegionItem, 'writing_mode' | 'manual_edited'>,
  policy: TypesetPolicy,
): 'vertical' | 'horizontal' {
  if (!region.manual_edited && policy.defaultWritingMode !== 'auto') {
    return policy.defaultWritingMode;
  }
  return region.writing_mode === 'horizontal' ? 'horizontal' : 'vertical';
}

export function parseHexRgb(hex?: string | null): [number, number, number] | null {
  if (!hex) return null;
  const clean = hex.trim().replace(/^#/, '');
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) return null;
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

export function hexLuma(hex?: string | null): number {
  const rgb = parseHexRgb(hex);
  if (!rgb) return 0;
  return 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
}

/** 方案 A：识别到近黑或中性灰字色时归位到默认字色（保护深底/偏暗底上的反白亮字） */
export function isNearBlackOrGrayHex(textHex?: string | null, bgHex?: string | null): boolean {
  const rgb = parseHexRgb(textHex);
  if (!rgb) return true;
  const chroma = Math.max(...rgb) - Math.min(...rgb);
  const luma = 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
  const bg = parseHexRgb(bgHex);
  if (bg) {
    const bgLuma = 0.299 * bg[0] + 0.587 * bg[1] + 0.114 * bg[2];
    if (bgLuma >= 145) {
      return ((chroma <= 28 && luma + 35 <= bgLuma) || (luma <= 80 && chroma <= 38)) && luma <= 225;
    }
    return luma <= 95 && chroma <= 38;
  }
  return (chroma <= 28 && luma <= 165) || (luma <= 80 && chroma <= 38);
}

export function resolveEffectiveTextColor(
  region: Pick<RegionItem, 'text_color' | 'manual_edited'> & { bg_color?: string | null },
  policy: TypesetPolicy,
): string {
  const fallback = policy.defaultTextColor || '#000000';
  if (region.manual_edited) return region.text_color || '#000000';
  if (!policy.autoTextColor) return fallback;
  if (isNearBlackOrGrayHex(region.text_color, region.bg_color)) return fallback;
  return region.text_color || fallback;
}

export function resolveEffectiveTextAlign(
  region: Pick<RegionItem, 'text_align' | 'manual_edited'>,
  policy: TypesetPolicy,
): AlignMode {
  if (!region.manual_edited) return policy.defaultTextAlign;
  return readAlign(region.text_align, policy.defaultTextAlign);
}

export function resolveEffectiveBlockAlign(
  region: Pick<RegionItem, 'style_json' | 'manual_edited'>,
  policy: TypesetPolicy,
): AlignMode {
  if (region.manual_edited && region.style_json) {
    try {
      const obj = JSON.parse(region.style_json) as { block_align?: unknown };
      if (obj && typeof obj === 'object') return readAlign(obj.block_align, policy.defaultBlockAlign);
    } catch {
      // 忽略无效 style_json
    }
  }
  return policy.defaultBlockAlign;
}
