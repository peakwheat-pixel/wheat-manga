import { computeAutoFontSize } from './autoFontFit';
import { ensureCustomFontLoaded } from './fontLoader';
import { captureGlyphs } from './pdfGlyphLayout';
import { wrapHorizontalParagraphs, wrapVerticalCells, type VerticalCell } from './textWrap';
import {
  DEFAULT_TYPESET_POLICY,
  resolveEffectiveBlockAlign,
  resolveEffectiveBoxPx,
  resolveEffectiveCustomFont,
  resolveEffectiveFontFamily,
  resolveEffectiveStroke,
  resolveEffectiveTextAlign,
  resolveEffectiveTextColor,
  resolveEffectiveWritingMode,
  shouldAutoFitFontSize,
  type TypesetPolicy,
} from './typesetPolicy';
import type { FontItem, PdfTextRun, RegionItem } from './types';

/** 预加载页面气泡依赖的自定义外置字体（含全局自动字体择优命中项）；strict=true 时缺失外置字体直接抛错 */
export async function preloadRegionFonts(
  regions: RegionItem[],
  fonts: FontItem[],
  strict = false,
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): Promise<void> {
  const targets = new Map<string, FontItem>();
  for (const r of regions) {
    const custom = resolveEffectiveCustomFont(r, fonts, policy);
    if (custom) {
      targets.set(custom.filename, custom);
    } else if (strict && r.font_family?.trim().startsWith('nm-custom-')) {
      throw new Error(`找不到引用的外置字体 "${r.font_family}"，请检查 fonts/ 目录后再导出`);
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

function drawVerticalCellItem(
  ctx: CanvasRenderingContext2D,
  cell: VerticalCell,
  colX: number,
  cy: number,
  fs: number,
  fontStack: string,
  boldPrefix: string,
  strokeCol: string | null,
  strokeW: number,
  outGlyphs: { ch: string; x: number; y: number; advance: number; sideways: boolean }[],
  stepY: number,
  onFlushVert?: () => void,
  onEmitTcyRuns?: (glyphs: { ch: string; x: number; y: number; advance: number; sideways: boolean }[], tcyFs: number) => void,
) {
  if (cell.tcy) {
    onFlushVert?.();
    const chars = Array.from(cell.text);
    const tcyFs = Math.max(8, fs * 0.82);
    const halfOffset = tcyFs * 0.28;
    const tcyAdv = tcyFs * 0.56;
    const tcyGlyphs: { ch: string; x: number; y: number; advance: number; sideways: boolean }[] = [];
    ctx.save();
    ctx.font = `${boldPrefix}${tcyFs}px ${fontStack}`;
    chars.forEach((ch, idx) => {
      const gx = colX + (idx === 0 ? -halfOffset : halfOffset);
      drawGlyph(ctx, ch, gx, cy, strokeCol, strokeW * 0.9, false);
      tcyGlyphs.push({ ch, x: gx - halfOffset, y: cy, advance: tcyAdv, sideways: false });
    });
    onEmitTcyRuns?.(tcyGlyphs, tcyFs);
    ctx.restore();
    return;
  }
  if (!cell.rotate && cell.text.length >= 2) {
    drawGlyph(ctx, cell.text, colX, cy, strokeCol, strokeW, false);
    outGlyphs.push({ ch: cell.text, x: colX, y: cy, advance: stepY, sideways: false });
    return;
  }
  if (cell.rotate && cell.text.length >= 2) {
    // 旋转双字单元（…… / ——）整体顺时针 90° 横跨两格中心，保持视觉连贯
    const midY = cy + stepY * 0.5;
    drawGlyph(ctx, cell.text, colX, midY, strokeCol, strokeW, true);
    Array.from(cell.text).forEach((ch, idx) => {
      outGlyphs.push({ ch, x: colX, y: cy + idx * stepY, advance: stepY, sideways: true });
    });
    return;
  }
  const drawX = cell.punctShift ? colX + fs * 0.22 : colX;
  const drawY = cell.punctShift ? cy - fs * 0.22 : cy;
  drawGlyph(ctx, cell.text, drawX, drawY, strokeCol, strokeW, cell.rotate);
  outGlyphs.push({ ch: cell.text, x: drawX, y: drawY, advance: stepY, sideways: cell.rotate });
}

function cellSteps(cell: VerticalCell): number {
  return !cell.tcy && cell.text.length >= 2 && (cell.text[0] === '…' || cell.text[0] === '—') ? 2 : 1;
}

/** 唯一排版真源：在 2D Canvas 上绘制译文并可选同步产出同源 PDF 文本布局快照 */
export function drawRegionTextOnCanvas(
  ctx: CanvasRenderingContext2D,
  r: RegionItem,
  pageW: number,
  pageH: number,
  fonts: FontItem[],
  outRuns?: PdfTextRun[],
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
) {
  const txt = r.translated_text.trim();
  if (!txt) return;

  const fam = resolveEffectiveFontFamily(r, fonts, policy);
  const boldPrefix = policy.autoBold ? '700 ' : '';
  const fs = shouldAutoFitFontSize(r, policy)
    ? computeAutoFontSize(ctx, r, pageW, pageH, fam, policy).fontSize
    : Math.max(
        8,
        Math.min(
          180,
          (r.font_size ?? policy.defaultFontSize ?? Math.max(14, Math.min(pageW, pageH) * 0.022)) +
            (r.manual_edited ? 0 : policy.fontSizeOffset),
        ),
      );

  const effectiveLh =
    !r.manual_edited && Math.abs((r.line_height || 1.25) - 1.25) < 1e-3
      ? policy.defaultLineHeight
      : (r.line_height || policy.defaultLineHeight || 1.15);

  const { bx, by, bw, bh } = resolveEffectiveBoxPx(r, pageW, pageH, policy);
  const writingMode = resolveEffectiveWritingMode(r, policy);
  const textAlign = resolveEffectiveTextAlign(r, policy);
  const blockAlign = resolveEffectiveBlockAlign(r, policy);
  const textColor = resolveEffectiveTextColor(r, policy);

  const cx = bx + bw / 2;
  const cy = by + bh / 2;
  const lineStep = fs * effectiveLh;
  const letterPx = fs * (r.letter_spacing || 0);
  const { color: strokeCol, width: strokeW } = resolveEffectiveStroke(r, policy, pageW, pageH);
  const extraPad = Math.max(0, policy.fontSizeOffset * 0.5);
  const clipPad = strokeW + 3 + extraPad;
  const clipMinX = -bw / 2 - clipPad;
  const clipMaxX = bw / 2 + clipPad;
  const clipMinY = -bh / 2 - clipPad;
  const clipMaxY = bh / 2 + clipPad;
  const layout = {
    cx, cy, angle: r.rotation, width: pageW, height: pageH, fs, stroke: strokeW,
    clip: { left: clipMinX, right: clipMaxX, top: clipMinY, bottom: clipMaxY },
  };

  ctx.save();
  ctx.translate(cx, cy);
  if (r.rotation) ctx.rotate((r.rotation * Math.PI) / 180);
  ctx.beginPath();
  ctx.rect(clipMinX, clipMinY, clipMaxX - clipMinX, clipMaxY - clipMinY);
  ctx.clip();

  ctx.font = `${boldPrefix}${fs}px ${fam}`;
  ctx.fillStyle = textColor;
  ctx.textBaseline = 'middle';

  if (writingMode === 'vertical') {
    ctx.textAlign = 'center';
    const stepY = Math.max(fs * 0.78, fs + letterPx);
    const cols = wrapVerticalCells(txt, bh * 0.94, stepY);
    const totalW = cols.length * lineStep;
    const firstColRight =
      blockAlign === 'start'
        ? bw / 2
        : blockAlign === 'end'
          ? -bw / 2 + totalW
          : totalW / 2;
    cols.forEach((cells, colIdx) => {
      const colX = firstColRight - (colIdx + 0.5) * lineStep;
      const totalSteps = cells.reduce((acc, c) => acc + cellSteps(c), 0);
      const colH = totalSteps * stepY;
      let curY = -colH / 2 + stepY / 2;
      if (textAlign === 'start') curY = -bh / 2 + stepY / 2;
      else if (textAlign === 'end') curY = bh / 2 - colH + stepY / 2;
      const captured: { ch: string; x: number; y: number; advance: number; sideways: boolean }[] = [];
      const flushVert = () => {
        if (outRuns && captured.length > 0) {
          captureGlyphs(ctx, captured, { ...layout, vertical: true, step: stepY }, outRuns);
        }
        captured.length = 0;
      };
      const emitTcy = (tcyGlyphs: { ch: string; x: number; y: number; advance: number; sideways: boolean }[], tcyFs: number) => {
        if (outRuns && tcyGlyphs.length > 0) {
          captureGlyphs(ctx, tcyGlyphs, { ...layout, fs: tcyFs, vertical: false, step: tcyFs }, outRuns);
        }
      };
      for (const cell of cells) {
        drawVerticalCellItem(
          ctx, cell, colX, curY, fs, fam, boldPrefix, strokeCol, strokeW, captured, stepY,
          flushVert, emitTcy,
        );
        curY += cellSteps(cell) * stepY;
      }
      flushVert();
    });
  } else {
    ctx.textAlign = 'left';
    const lines = wrapHorizontalParagraphs(ctx, txt, bw * 0.94, letterPx);
    const totalH = lines.length * lineStep;
    const startY =
      blockAlign === 'start'
        ? -bh / 2 + lineStep / 2
        : blockAlign === 'end'
          ? bh / 2 - totalH + lineStep / 2
          : -totalH / 2 + lineStep / 2;
    lines.forEach((lineObj, rowIdx) => {
      const y = startY + rowIdx * lineStep;
      const chars = Array.from(lineObj.text);
      const advances = chars.map((ch) => ctx.measureText(ch).width + letterPx);
      let x = -lineObj.width / 2;
      if (textAlign === 'start') x = -bw / 2;
      else if (textAlign === 'end') x = bw / 2 - lineObj.width;
      const starts: number[] = [];
      chars.forEach((ch, i) => {
        starts.push(x);
        drawGlyph(ctx, ch, x, y, strokeCol, strokeW, false);
        x += advances[i];
      });
      if (outRuns) captureGlyphs(ctx, chars.map((ch, i) => ({
        ch, x: starts[i], y, advance: advances[i], sideways: false,
      })), { ...layout, vertical: false, step: lineStep }, outRuns);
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
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
) {
  for (const r of regions) {
    drawRegionTextOnCanvas(ctx, r, pageW, pageH, fonts, outRuns, policy);
  }
}
