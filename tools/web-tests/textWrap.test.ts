// 横排换行的回归测试（node --test，直接运行 TypeScript 源码）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { wrapHorizontalParagraphs } from '../../src/lib/textWrap.ts';

// 每个字符宽 10px 的等宽度量，足以复现「单个词比整行还宽」
function fakeCtx(charWidth = 10): CanvasRenderingContext2D {
  const measureText = (s: string) => ({ width: Array.from(s).length * charWidth });
  return { measureText } as unknown as CanvasRenderingContext2D;
}

// 审计 P2-E：比整行还宽的英文词必须逐字拆开，不能绕过拆词整段溢出到气泡之外
test('超宽英文词被逐字拆分，每行都不超过行宽', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), 'SUPERLONGWORD', 50, 0);
  assert.deepEqual(lines.map((l) => l.text), ['SUPER', 'LONGW', 'ORD']);
  assert.ok(lines.every((l) => l.width <= 50));
  assert.equal(lines.map((l) => l.text).join(''), 'SUPERLONGWORD', '拆分不得丢字');
});

test('行宽不足以放下单个字符时仍每行一个字', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), 'ABCDEF', 12, 0);
  assert.deepEqual(lines.map((l) => l.text), ['A', 'B', 'C', 'D', 'E', 'F']);
});

test('带字间距时同样受行宽约束，且不丢字', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), 'hello world foo', 150, 5);
  assert.ok(lines.length >= 2, '字间距计入宽度后应断成多行');
  assert.ok(lines.every((l) => l.width <= 150));
  assert.equal(lines.map((l) => l.text).join(''), 'hello world foo');
});

// 避头尾：行首禁用的标点挂到上一行末尾，而不是单独出现在新行开头
test('中文标点不会出现在行首', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), '你好，世界。再见', 30, 0);
  assert.deepEqual(lines.map((l) => l.text), ['你好，', '世界。', '再见']);
});

test('手动换行与空行保持原样', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), '甲\r\n乙\n\n丙', 1000, 0);
  assert.deepEqual(lines.map((l) => l.text), ['甲', '乙', '', '丙']);
});
