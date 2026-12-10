// 画布命中检测的回归测试：右键菜单与左键点选用同一个矩形（NM-063）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import type { RegionItem } from '../../src/lib/types.ts';
import { hitRegionAt, regionHitBoxNorm } from '../../src/components/workbench/canvasHitTest.ts';
import { DEFAULT_TYPESET_POLICY } from '../../src/lib/typesetPolicy.ts';

type Box = [number, number, number, number];

const SIZE = 1000;
const PADDED = { ...DEFAULT_TYPESET_POLICY, boxPaddingPx: 6 };

function region(id: string, box: Box, locked = false): RegionItem {
  return { id, bbox_x: box[0], bbox_y: box[1], bbox_w: box[2], bbox_h: box[3], region_locked: locked } as unknown as RegionItem;
}

function inside(box: Box, nx: number, ny: number): boolean {
  return nx >= box[0] && nx <= box[0] + box[2] && ny >= box[1] && ny <= box[1] + box[3];
}

test('右键在框边缘的偏移区域能选中，和左键点到的框相同', () => {
  const a = region('a', [0.2, 0.2, 0.1, 0.1]);
  // 设了气泡框偏移：可点范围向外扩 6px（0.006），边缘这一点在原始框外、在可点范围内
  const clickable = regionHitBoxNorm(a, SIZE, SIZE, PADDED);
  const edgeX = 0.2 - 0.003;
  assert.equal(inside(clickable, edgeX, 0.25), true, '该点在画布上框的可点范围内');
  assert.equal(inside([0.2, 0.2, 0.1, 0.1], edgeX, 0.25), false, '该点不在原始框内');
  assert.equal(hitRegionAt([a], edgeX, 0.25, SIZE, SIZE, PADDED)?.id, 'a');
});

test('没设偏移或整框锁定时按原始框命中', () => {
  const a = region('a', [0.2, 0.2, 0.1, 0.1]);
  assert.equal(hitRegionAt([a], 0.197, 0.25, SIZE, SIZE, DEFAULT_TYPESET_POLICY), null);
  assert.equal(hitRegionAt([a], 0.25, 0.25, SIZE, SIZE, DEFAULT_TYPESET_POLICY)?.id, 'a');
  const locked = region('b', [0.2, 0.2, 0.1, 0.1], true);
  assert.equal(hitRegionAt([locked], 0.197, 0.25, SIZE, SIZE, PADDED), null);
  assert.equal(hitRegionAt([locked], 0.25, 0.25, SIZE, SIZE, PADDED)?.id, 'b');
});

test('重叠时命中最上层的框，与鼠标点到的一致', () => {
  const bottom = region('bottom', [0.1, 0.1, 0.3, 0.3]);
  const top = region('top', [0.2, 0.2, 0.3, 0.3]);
  assert.equal(hitRegionAt([bottom, top], 0.25, 0.25, SIZE, SIZE, DEFAULT_TYPESET_POLICY)?.id, 'top');
  assert.equal(hitRegionAt([bottom, top], 0.12, 0.12, SIZE, SIZE, DEFAULT_TYPESET_POLICY)?.id, 'bottom');
  assert.equal(hitRegionAt([bottom, top], 0.9, 0.9, SIZE, SIZE, DEFAULT_TYPESET_POLICY), null);
});

test('页面尺寸未知时按原始框命中，不会算出无效的坐标', () => {
  const a = region('a', [0.2, 0.2, 0.1, 0.1]);
  assert.equal(hitRegionAt([a], 0.25, 0.25, 0, 0, PADDED)?.id, 'a');
  assert.equal(hitRegionAt([a], 0.197, 0.25, 0, 0, PADDED), null);
});
