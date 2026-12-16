import assert from 'node:assert/strict';
import { test } from 'node:test';

import { computeVirtualWindow } from '../../src/components/workbench/useVirtualList.ts';

test('computeVirtualWindow 正确切片 3360 项变高列表并保持总高度', () => {
  const count = 3360;
  const heights = Array.from({ length: count }, (_, i) => (i % 50 === 0 ? 174 : 142));
  const offsets: number[] = [];
  let totalHeight = 0;
  for (const h of heights) {
    offsets.push(totalHeight);
    totalHeight += h;
  }

  const topWin = computeVirtualWindow(offsets, totalHeight, 0, 600, 4);
  assert.equal(topWin.start, 0);
  assert.equal(topWin.padTop, 0);
  assert.ok(topWin.end < 20, `顶部仅挂载少量节点: ${topWin.end}`);

  const midScroll = offsets[1500];
  const midWin = computeVirtualWindow(offsets, totalHeight, midScroll, 600, 6);
  assert.ok(midWin.start >= 1490 && midWin.start <= 1496);
  assert.ok(midWin.end - midWin.start <= 25, `视口仅渲染 ~20 项，实际 ${midWin.end - midWin.start}`);
  assert.equal(midWin.padTop, offsets[midWin.start]);
  assert.equal(midWin.padBottom, totalHeight - offsets[midWin.end]);

  const bottomWin = computeVirtualWindow(offsets, totalHeight, totalHeight - 400, 600, 4);
  assert.equal(bottomWin.end, count);
  assert.equal(bottomWin.padBottom, 0);

  const empty = computeVirtualWindow([], 0, 0, 600, 4);
  assert.deepEqual(empty, { start: 0, end: 0, padTop: 0, padBottom: 0 });

  // 列表骤缩（例如切到「失败」仅剩 5 项）时滞留的大 scrollTop 须被安全钳制
  const shrunkOffsets = [0, 142, 284, 426, 568];
  const shrunkWin = computeVirtualWindow(shrunkOffsets, 710, 450000, 600, 4);
  assert.equal(shrunkWin.start, 0);
  assert.equal(shrunkWin.end, 5);
});
