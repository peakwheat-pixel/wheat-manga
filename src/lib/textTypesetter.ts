import { ensureCustomFontLoaded, findMatchingCustomFont, resolveRegionFontFamily } from './fontLoader';
import { wrapHorizontalParagraphs, wrapVerticalColumns } from './textWrap';
import type { FontItem, PdfTextRun, RegionItem } from './types';

/** 竖排需顺时针旋转 90° 的字符（含长音号 ー、破折号、省略号、括号与 ASCII 字母数字） */
const VERTICAL_ROTATE_CHARS = new Set(
  '—―－ー…⋯～~()（）[]〔〕【】《》「」『』〈〉-',
);

function shouldRotateInVertical(ch: string): boolean {
  if (VERTICAL_ROTATE_CHARS.has(ch)) return true;
  const code = ch.codePointAt(0) ?? 0;
  return code >= 0x21 && code <= 0x7e;
}

/** 预加载页面气泡依赖的自定义外置字体；strict=true 时缺失外置字体或加载失败直接抛错 */
export async function preloadRegionFonts(
  regions: RegionItem[],
  fonts: FontItem[],
  strict = false,
): Promise<void> {
  const targets = new Map<string, FontItem>();
  for (const r of regions) {
    const raw = r.font_family?.trim();
    if (!raw) continue;
    const custom = findMatchingCustomFont(raw, fonts);
    if (custom) {
      targets.set(custom.filename, custom);
    } else if (strict && raw.startsWith('nm-custom-')) {
      throw new Error(`找不到引用的外置字体 "${raw}"，请检查 fonts/ 目录后再导出`);
    }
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

function toNormalizedPagePt(
  cx: number,
  cy: number,
  lx: number,
  ly: number,
  rotDeg: number,
  pageW: number,
  pageH: number,
): { x: number; y: number } {
  const rad = (rotDeg * Math.PI) / 180;
  const cos = Math.cos(rad);
  const sin = Math.sin(rad);
  const px = cx + lx * cos - ly * sin;
  const py = cy + lx * sin + ly * cos;
  return { x: px / Math.max(1, pageW), y: py / Math.max(1, pageH) };
}

/** 区间与裁剪框是否相交。裁剪框外的内容画布不会画出，也就不该进入「可检索」文本层 */
function intersectsClip(min: number, max: number, clipMin: number, clipMax: number): boolean {
  return max > clipMin && min < clipMax;
}

/** 同一行 / 列内落入裁剪框的连续字符段的首尾索引；全部在框外时返回 null */
function visibleSpan(
  spans: Array<{ min: number; max: number }>,
  clipMin: number,
  clipMax: number,
): { first: number; last: number } | null {
  let first = -1;
  let last = -1;
  spans.forEach((s, i) => {
    if (intersectsClip(s.min, s.max, clipMin, clipMax)) {
      if (first < 0) first = i;
      last = i;
    }
  });
  return first < 0 ? null : { first, last };
}

/** 唯一排版真源：在 2D Canvas 上绘制译文并可选同步产出同源 PDF 文本布局快照 */
export function drawRegionTextOnCanvas(
  ctx: CanvasRenderingContext2D,
  r: RegionItem,
  pageW: number,
  pageH: number,
  fonts: FontItem[],
  outRuns?: PdfTextRun[],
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
  const clipPad = strokeW + 2;
  const clipMinX = -bw / 2 - clipPad;
  const clipMaxX = bw / 2 + clipPad;
  const clipMinY = -bh / 2 - clipPad;
  const clipMaxY = bh / 2 + clipPad;
  // 字形外接半径的保守估计（含描边），用于判断行 / 列 / 字是否落在裁剪框内
  const glyphHalf = fs * 0.6 + strokeW;

  ctx.save();
  ctx.translate(cx, cy);
  if (r.rotation) ctx.rotate((r.rotation * Math.PI) / 180);
  ctx.beginPath();
  ctx.rect(clipMinX, clipMinY, clipMaxX - clipMinX, clipMaxY - clipMinY);
  ctx.clip();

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
      if (!outRuns || !intersectsClip(colX - glyphHalf, colX + glyphHalf, clipMinX, clipMaxX)) return;
      const span = visibleSpan(
        chars.map((_ch, ci) => ({ min: startY + ci * stepY - glyphHalf, max: startY + ci * stepY + glyphHalf })),
        clipMinY,
        clipMaxY,
      );
      if (!span) return;
      const pt = toNormalizedPagePt(
        cx, cy, colX, startY + span.first * stepY + fs * 0.35, r.rotation, pageW, pageH,
      );
      const visible = chars.slice(span.first, span.last + 1);
      outRuns.push({
        text: visible.join(''),
        x: pt.x,
        y: pt.y,
        font_size: fs,
        rotation: r.rotation,
        vertical: true,
        step_y: stepY,
        advances: visible.map(() => stepY),
      });
    });
  } else {
    ctx.textAlign = 'left';
    const lines = wrapHorizontalParagraphs(ctx, txt, bw, letterPx);
    const totalH = lines.length * lineStep;
    const startY = -totalH / 2 + lineStep / 2;
    lines.forEach((lineObj, rowIdx) => {
      const y = startY + rowIdx * lineStep;
      const chars = Array.from(lineObj.text);
      // 绘制与快照共用同一组逐字步进，PDF 文本层的每个字符才能落在画布像素所在的位置
      const advances = chars.map((ch) => ctx.measureText(ch).width + letterPx);
      let x = -lineObj.width / 2;
      if (r.text_align === 'start') x = -bw / 2;
      else if (r.text_align === 'end') x = bw / 2 - lineObj.width;
      const starts: number[] = [];
      chars.forEach((ch, i) => {
        starts.push(x);
        drawGlyph(ctx, ch, x, y, strokeCol, strokeW, false);
        x += advances[i];
      });
      if (!outRuns || lineObj.text.trim().length === 0) return;
      if (!intersectsClip(y - glyphHalf, y + glyphHalf, clipMinY, clipMaxY)) return;
      const span = visibleSpan(
        starts.map((s, i) => ({ min: s - strokeW, max: s + advances[i] + strokeW })),
        clipMinX,
        clipMaxX,
      );
      if (!span) return;
      const pt = toNormalizedPagePt(
        cx, cy, starts[span.first], y + fs * 0.35, r.rotation, pageW, pageH,
      );
      const visible = chars.slice(span.first, span.last + 1);
      outRuns.push({
        text: visible.join(''),
        x: pt.x,
        y: pt.y,
        font_size: fs,
        rotation: r.rotation,
        vertical: false,
        step_y: lineStep,
        advances: advances.slice(span.first, span.last + 1),
      });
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
  outRuns?: PdfTextRun[],
) {
  for (const r of regions) {
    drawRegionTextOnCanvas(ctx, r, pageW, pageH, fonts, outRuns);
  }
}
