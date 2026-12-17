import type { Canvas2DContext } from './textWrap.ts';
import type { PdfTextRun } from './types';

interface Box { left: number; right: number; top: number; bottom: number }
interface Layout {
  cx: number; cy: number; angle: number; width: number; height: number;
  clip: Box; fs: number; stroke: number; step: number; vertical: boolean;
}
interface Glyph {
  ch: string; x: number; y: number; advance: number; sideways: boolean;
}

// 字形先被局部矩形裁切，再随气泡旋转。按两矩形的四条投影轴排除完全落在页面外的字。
function onPage(box: Box, l: Layout) {
  const a = l.angle * Math.PI / 180;
  const c = Math.cos(a), s = Math.sin(a);
  const dx = (box.right - box.left) / 2, dy = (box.bottom - box.top) / 2;
  if (dx <= 0 || dy <= 0) return false;
  const x = box.left + dx, y = box.top + dy;
  const w = l.width / 2, h = l.height / 2;
  const u = l.cx + c * x - s * y - w, v = l.cy + s * x + c * y - h;
  const ac = Math.abs(c), as = Math.abs(s);
  return Math.abs(u) < w + ac * dx + as * dy && Math.abs(v) < h + as * dx + ac * dy
    && Math.abs(u * c + v * s) < dx + ac * w + as * h
    && Math.abs(v * c - u * s) < dy + as * w + ac * h;
}

function visible(ctx: Canvas2DContext, g: Glyph, l: Layout) {
  const m = ctx.measureText(g.ch);
  let left = -m.actualBoundingBoxLeft, right = m.actualBoundingBoxRight;
  let top = -m.actualBoundingBoxAscent, bottom = m.actualBoundingBoxDescent;
  if (!g.ch.trim() || ![left, right, top, bottom].every(Number.isFinite)) {
    left = l.vertical ? -m.width / 2 : 0;
    right = left + m.width;
    top = -l.fs / 2;
    bottom = l.fs / 2;
  }
  if (g.sideways) [left, right, top, bottom] = [-bottom, -top, left, right];
  return onPage({
    left: Math.max(l.clip.left, g.x + left - l.stroke),
    right: Math.min(l.clip.right, g.x + right + l.stroke),
    top: Math.max(l.clip.top, g.y + top - l.stroke),
    bottom: Math.min(l.clip.bottom, g.y + bottom + l.stroke),
  }, l);
}

export function captureGlyphs(ctx: Canvas2DContext, glyphs: Glyph[], l: Layout, out: PdfTextRun[]) {
  const a = l.angle * Math.PI / 180;
  let segment: Glyph[] = [];
  const flush = () => {
    if (!segment.length) return;
    const first = segment[0];
    const text = segment.map((g) => g.ch).join('');
    const advances = segment.map((g) => g.advance);
    segment = [];
    if (!text.trim()) return;
    const x = first.x - (first.sideways ? l.fs * 0.35 : 0);
    const y = first.y + (first.sideways ? -l.fs / 2 : l.fs * 0.35);
    out.push({
      text, advances,
      x: (l.cx + x * Math.cos(a) - y * Math.sin(a)) / l.width,
      y: (l.cy + x * Math.sin(a) + y * Math.cos(a)) / l.height,
      font_size: l.fs, rotation: l.angle + (first.sideways ? 90 : 0),
      vertical: l.vertical && !first.sideways, step_y: l.step,
    });
  };
  for (const g of glyphs) {
    if (!visible(ctx, g, l)) { flush(); continue; }
    if (g.sideways) flush();
    segment.push(g);
    if (g.sideways) flush();
  }
  flush();
}
