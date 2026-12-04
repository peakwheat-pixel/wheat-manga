import { ensureCustomFontLoaded, findMatchingCustomFont, resolveRegionFontFamily } from './fontLoader';
import type { FontItem, RegionItem } from './types';

/** 竖排需顺时针旋转 90° 的字符（含长音号 ー、破折号、省略号、括号与 ASCII 字母数字） */
const VERTICAL_ROTATE_CHARS = new Set(
  '—―－ー…⋯～~()（）[]〔〕【】《》「」『』〈〉-',
);

function shouldRotateInVertical(ch: string): boolean {
  if (VERTICAL_ROTATE_CHARS.has(ch)) return true;
  const code = ch.codePointAt(0) ?? 0;
  return code >= 0x21 && code <= 0x7e;
}

/** 预加载页面气泡依赖的自定义外置字体；strict=true 时加载失败直接抛错，避免导出静默回退 */
export async function preloadRegionFonts(
  regions: RegionItem[],
  fonts: FontItem[],
  strict = false,
): Promise<void> {
  const targets = new Map<string, FontItem>();
  for (const r of regions) {
    const custom = findMatchingCustomFont(r.font_family, fonts);
    if (custom) targets.set(custom.filename, custom);
  }
  await Promise.all(
    Array.from(targets.values()).map(async (f) => {
      try {
        await ensureCustomFontLoaded(f);
      } catch (err) {
        if (strict) {
          throw new Error(`加载外置字体 "${f.name}" (${f.filename}) 失败: ${String(err)}`);
        }
      }
    }),
  );
  if (typeof document !== 'undefined' && document.fonts) {
    await document.fonts.ready;
  }
}

function wrapHorizontalParagraphs(
  ctx: CanvasRenderingContext2D,
  text: string,
  maxWidth: number,
  letterPx: number,
): { text: string; width: number }[] {
  const rawParagraphs = text.replace(/\r\n?/g, '\n').split('\n');
  const out: { text: string; width: number }[] = [];
  const limit = Math.max(12, maxWidth);

  for (const para of rawParagraphs) {
    const chars = Array.from(para);
    if (chars.length === 0) {
      out.push({ text: '', width: 0 });
      continue;
    }
    let curChars: string[] = [];
    let curW = 0;
    for (const ch of chars) {
      const chW = ctx.measureText(ch).width + (curChars.length > 0 ? letterPx : 0);
      if (curChars.length > 0 && curW + chW > limit) {
        out.push({ text: curChars.join(''), width: curW });
        curChars = [ch];
        curW = ctx.measureText(ch).width;
      } else {
        curChars.push(ch);
        curW += chW;
      }
    }
    if (curChars.length > 0) {
      out.push({ text: curChars.join(''), width: curW });
    }
  }
  return out;
}

function wrapVerticalColumns(text: string, maxHeight: number, stepY: number): string[][] {
  const rawCols = text.replace(/\r\n?/g, '\n').split('\n');
  const maxChars = Math.max(1, Math.floor(maxHeight / Math.max(6, stepY)));
  const cols: string[][] = [];
  for (const raw of rawCols) {
    const chars = Array.from(raw);
    if (chars.length === 0) {
      cols.push([]);
      continue;
    }
    for (let i = 0; i < chars.length; i += maxChars) {
      cols.push(chars.slice(i, i + maxChars));
    }
  }
  return cols;
}

function drawGlyph(
  ctx: CanvasRenderingContext2D,
  ch: string,
  x: number,
  y: number,
  stroke: string | null,
  strokeWidth: number,
  rotate: boolean,
) {
  ctx.save();
  ctx.translate(x, y);
  if (rotate) ctx.rotate(Math.PI / 2);
  if (stroke && strokeWidth > 0) {
    ctx.lineJoin = 'round';
    ctx.lineWidth = strokeWidth * 2;
    ctx.strokeStyle = stroke;
    ctx.strokeText(ch, 0, 0);
  }
  ctx.fillText(ch, 0, 0);
  ctx.restore();
}

/** 唯一排版真源：在 2D Canvas 上按工作台精确布局参数绘制单个气泡译文 */
export function drawRegionTextOnCanvas(
  ctx: CanvasRenderingContext2D,
  r: RegionItem,
  pageW: number,
  pageH: number,
  fonts: FontItem[],
) {
  const txt = r.translated_text.trim();
  if (!txt) return;

  const fs = r.font_size ?? Math.max(14, Math.min(pageW, pageH) * 0.022);
  const fam = resolveRegionFontFamily(r.font_family, fonts);
  const bx = r.bbox_x * pageW;
  const by = r.bbox_y * pageH;
  const bw = Math.max(16, r.bbox_w * pageW);
  const bh = Math.max(16, r.bbox_h * pageH);
  const cx = bx + bw / 2;
  const cy = by + bh / 2;
  const lineStep = fs * (r.line_height || 1.25);
  const letterPx = fs * (r.letter_spacing || 0);
  const strokeCol = r.stroke_color && r.stroke_width > 0 ? r.stroke_color : null;
  const strokeW = r.stroke_width > 0 ? r.stroke_width : 0;

  ctx.save();
  ctx.translate(cx, cy);
  if (r.rotation) ctx.rotate((r.rotation * Math.PI) / 180);
  ctx.font = `${fs}px ${fam}`;
  ctx.fillStyle = r.text_color || '#000000';
  ctx.textBaseline = 'middle';

  if (r.writing_mode === 'vertical') {
    ctx.textAlign = 'center';
    const stepY = Math.max(fs * 0.75, fs + letterPx);
    const cols = wrapVerticalColumns(txt, bh, stepY);
    const totalW = cols.length * lineStep;
    cols.forEach((chars, colIdx) => {
      const colX = totalW / 2 - (colIdx + 0.5) * lineStep;
      const colH = chars.length * stepY;
      let startY = -colH / 2 + stepY / 2;
      if (r.text_align === 'start') startY = -bh / 2 + stepY / 2;
      else if (r.text_align === 'end') startY = bh / 2 - colH + stepY / 2;
      chars.forEach((ch, ci) => {
        drawGlyph(ctx, ch, colX, startY + ci * stepY, strokeCol, strokeW, shouldRotateInVertical(ch));
      });
    });
  } else {
    ctx.textAlign = 'left';
    const lines = wrapHorizontalParagraphs(ctx, txt, bw, letterPx);
    const totalH = lines.length * lineStep;
    const startY = -totalH / 2 + lineStep / 2;
    lines.forEach((lineObj, rowIdx) => {
      const y = startY + rowIdx * lineStep;
      let x = -lineObj.width / 2;
      if (r.text_align === 'start') x = -bw / 2;
      else if (r.text_align === 'end') x = bw / 2 - lineObj.width;
      const chars = Array.from(lineObj.text);
      for (let i = 0; i < chars.length; i += 1) {
        const ch = chars[i];
        const cw = ctx.measureText(ch).width;
        drawGlyph(ctx, ch, x, y, strokeCol, strokeW, false);
        x += cw + letterPx;
      }
    });
  }
  ctx.restore();
}

export function drawPageRegionsOnCanvas(
  ctx: CanvasRenderingContext2D,
  regions: RegionItem[],
  pageW: number,
  pageH: number,
  fonts: FontItem[],
) {
  for (const r of regions) {
    drawRegionTextOnCanvas(ctx, r, pageW, pageH, fonts);
  }
}
