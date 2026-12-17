import { tokenizeVerticalPara, wrapHorizontalParagraphs, wrapVerticalCells, type Canvas2DContext } from './textWrap.ts';
import type { RegionItem } from './types.ts';
import {
  resolveEffectiveBoxPx,
  resolveEffectiveWritingMode,
  type TypesetPolicy,
} from './typesetPolicy.ts';

export interface AutoFontFitResult {
  fontSize: number;
  baseAutoSize: number;
  overflow: boolean;
}

function verticalColumnSlots(col: { text: string; tcy: boolean }[]): number {
  let slots = 0;
  for (const c of col) {
    slots += !c.tcy && c.text.length >= 2 && (c.text[0] === '…' || c.text[0] === '—') ? 2 : 1;
  }
  return slots;
}

function fitsRegionBox(
  ctx: Canvas2DContext,
  text: string,
  writingMode: 'vertical' | 'horizontal',
  fs: number,
  lineHeight: number,
  letterSpacing: number,
  availW: number,
  availH: number,
  fontStack: string,
  bold: boolean,
): boolean {
  const lineStep = fs * lineHeight;
  const letterPx = fs * letterSpacing;
  if (writingMode === 'vertical') {
    const stepY = Math.max(fs * 0.78, fs + letterPx);
    const cols = wrapVerticalCells(text, availH, stepY);
    const totalW = cols.length * lineStep;
    const maxColH = cols.reduce((m, c) => Math.max(m, verticalColumnSlots(c) * stepY), 0);
    return totalW <= availW + 0.5 && maxColH <= availH + 0.5;
  }
  ctx.font = `${bold ? '700 ' : ''}${fs}px ${fontStack}`;
  const lines = wrapHorizontalParagraphs(ctx, text, availW, letterPx);
  const maxLineW = lines.reduce((m, l) => Math.max(m, l.width), 0);
  const totalH = lines.length * lineStep;
  return maxLineW <= availW + 0.5 && totalH <= availH + 0.5;
}

/** 按气泡像素面积与实际文本换行结果二分查找最贴合气泡/原文尺寸的自动字号 */
export function computeAutoFontSize(
  ctx: Canvas2DContext,
  region: Pick<
    RegionItem,
    | 'translated_text'
    | 'writing_mode'
    | 'bbox_x'
    | 'bbox_y'
    | 'bbox_w'
    | 'bbox_h'
    | 'region_locked'
    | 'line_height'
    | 'letter_spacing'
    | 'manual_edited'
  >,
  pageW: number,
  pageH: number,
  fontStack: string,
  policy: TypesetPolicy,
): AutoFontFitResult {
  const txt = region.translated_text.trim();
  const { bw, bh } = resolveEffectiveBoxPx(region, pageW, pageH, policy);
  const writingMode = resolveEffectiveWritingMode(region, policy);
  const availW = Math.max(12, bw * 0.94);
  const availH = Math.max(12, bh * 0.94);
  const lineHeight =
    !region.manual_edited && Math.abs((region.line_height || 1.25) - 1.25) < 1e-3
      ? policy.defaultLineHeight
      : (region.line_height || policy.defaultLineHeight || 1.15);
  const letterSpacing = region.letter_spacing || 0;
  const pageShort = Math.max(400, Math.min(pageW, pageH));
  const boxShort = Math.min(bw, bh);

  const unitCount =
    writingMode === 'vertical'
      ? Math.max(1, tokenizeVerticalPara(txt.replace(/\s+/g, '')).length)
      : Math.max(1, Array.from(txt.replace(/\s+/g, '')).length);

  const minFs = Math.max(11, Math.round(pageShort * 0.011));
  const shortTextBoost = unitCount <= 4;
  const maxByBox = shortTextBoost ? boxShort * 0.88 : boxShort * 0.72;
  const maxByPage = shortTextBoost ? pageShort * 0.068 : pageShort * 0.056;
  const maxFs = Math.max(minFs, Math.min(120, Math.round(Math.min(maxByBox, maxByPage))));

  if (!txt) {
    const fallback = Math.max(8, Math.min(180, Math.round(minFs + policy.fontSizeOffset)));
    return { fontSize: fallback, baseAutoSize: minFs, overflow: false };
  }

  let lo = minFs;
  let hi = maxFs;
  let best = minFs;
  let anyFit = false;

  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (
      fitsRegionBox(
        ctx,
        txt,
        writingMode,
        mid,
        lineHeight,
        letterSpacing,
        availW,
        availH,
        fontStack,
        policy.autoBold,
      )
    ) {
      best = mid;
      anyFit = true;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }

  const finalFs = Math.max(8, Math.min(180, Math.round(best + policy.fontSizeOffset)));
  return {
    fontSize: finalFs,
    baseAutoSize: best,
    overflow: !anyFit,
  };
}
