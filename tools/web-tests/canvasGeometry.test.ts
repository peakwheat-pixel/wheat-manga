import assert from 'node:assert/strict';
import { test } from 'node:test';

import { computeResizedBox, nudgeRegionBox } from '../../src/components/workbench/canvasGeometry.ts';

test('nudgeRegionBox 正确微调坐标并钳制在页面边界内', () => {
  const moved = nudgeRegionBox([0.2, 0.3, 0.15, 0.2], 0.01, -0.02);
  assert.ok(Math.abs(moved[0] - 0.21) < 1e-9);
  assert.ok(Math.abs(moved[1] - 0.28) < 1e-9);
  assert.equal(moved[2], 0.15);
  assert.equal(moved[3], 0.2);

  const clampedMin = nudgeRegionBox([0.005, 0.01, 0.2, 0.2], -0.05, -0.05);
  assert.deepEqual(clampedMin, [0, 0, 0.2, 0.2]);

  const clampedMax = nudgeRegionBox([0.78, 0.79, 0.2, 0.2], 0.1, 0.1);
  assert.ok(Math.abs(clampedMax[0] - 0.8) < 1e-9);
  assert.ok(Math.abs(clampedMax[1] - 0.8) < 1e-9);
});

test('computeResizedBox 保护最小宽高且不越界', () => {
  const shrunk = computeResizedBox([0.1, 0.1, 0.05, 0.05], 'se', -0.2, -0.2);
  assert.ok(shrunk[2] >= 0.015 - 1e-9);
  assert.ok(shrunk[3] >= 0.015 - 1e-9);
});
