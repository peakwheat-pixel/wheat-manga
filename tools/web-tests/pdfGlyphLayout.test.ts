// PDF 文本层排版快照的回归测试（node --test，直接运行 TypeScript 源码）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { captureGlyphs } from '../../src/lib/pdfGlyphLayout.ts';
import type { PdfTextRun } from '../../src/lib/types.ts';

// 字形框：基线两侧各伸出一个字号宽，左右各伸出半个字号
function fakeCtx(): CanvasRenderingContext2D {
  const measureText = () => ({
    actualBoundingBoxLeft: 10, actualBoundingBoxRight: 10, actualBoundingBoxAscent: 16, actualBoundingBoxDescent: 4, width: 20,
  });
  return { measureText } as unknown as CanvasRenderingContext2D;
}

function layout(angle = 0) {
  return {
    cx: 100, cy: 100, angle, width: 200, height: 200,
    clip: { left: 0, right: 200, top: 0, bottom: 200 }, fs: 20, stroke: 0, step: 20, vertical: false,
  };
}

function glyph(ch: string, x: number, y: number, sideways = false) {
  return { ch, x, y, advance: 20, sideways };
}

// 审计 P2-F：完全落在页面外的字不进入文本层，否则会被后端钳到页边、在页边检索到画面里没有的文字
test('完全在页面外的字被剔除，页内的字按原位置保留', () => {
  const out: PdfTextRun[] = [];
  captureGlyphs(fakeCtx(), [glyph('A', 10, 100), glyph('B', 60, 100), glyph('C', 260, 100)], layout(), out);
  assert.deepEqual(out.map((r) => r.text), ['AB']);
  // 输出坐标含气泡中心偏移：页面位置 = (cx + x, cy + y + 0.35 字号)
  assert.equal(out[0].x, (100 + 10) / 200);
  assert.equal(out[0].y, (100 + 100 + 20 * 0.35) / 200);
});

test('页外的字把一行切成两段，各自带自己的起点', () => {
  const out: PdfTextRun[] = [];
  captureGlyphs(fakeCtx(), [glyph('A', 10, 100), glyph('Z', 300, 100), glyph('B', 60, 100)], layout(), out);
  assert.deepEqual(out.map((r) => r.text), ['A', 'B']);
  assert.equal(out[1].x, (100 + 60) / 200);
});

test('被气泡框裁掉的角落里的字同样不进入文本层', () => {
  const l = { ...layout(), clip: { left: 0, right: 100, top: 0, bottom: 100 } };
  const out: PdfTextRun[] = [];
  captureGlyphs(fakeCtx(), [glyph('A', 40, 80), glyph('B', 150, 150)], l, out);
  assert.deepEqual(out.map((r) => r.text), ['A']);
});

// 旋转 90°：局部坐标的 y 轴变成页面的 x 轴，页面 x = cx - y；局部 (0, 130) 落在左边缘之外
test('旋转后的页面边界按旋转后的位置判断', () => {
  const out: PdfTextRun[] = [];
  captureGlyphs(fakeCtx(), [glyph('A', 0, 130), glyph('B', 0, 60)], layout(90), out);
  assert.deepEqual(out.map((r) => r.text), ['B']);
});
