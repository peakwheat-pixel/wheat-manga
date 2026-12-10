// 全局排版默认值的值域必须与后端 settings_validation.rs 一致（N40 / V63）：
// 前端按它钳制、输入框 min/max 也引用它。这里固定住具体数值，
// 后端改了校验范围时这个测试会失败，提醒同步。
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { TYPESET_DEFAULT_RANGES } from '../../src/lib/typesetPolicy.ts';

test('全局排版默认值的前端值域与后端校验一致', () => {
  // 后端 settings_validation.rs：font_size 8..=180、line_height 0.8..=3.0、stroke_width 0..=12
  assert.deepEqual(
    { ...TYPESET_DEFAULT_RANGES.fontSize },
    { min: 8, max: 180, fallback: 26 },
    '字号默认值',
  );
  assert.deepEqual(
    { ...TYPESET_DEFAULT_RANGES.lineHeight },
    { min: 0.8, max: 3, fallback: 1.15 },
    '行间距（修复前前端只到 2.5，键入 2.8 会被静默改成 2.5）',
  );
  assert.deepEqual(
    { ...TYPESET_DEFAULT_RANGES.strokeWidth },
    { min: 0, max: 12, fallback: 3 },
    '描边宽度（修复前前端只到 10，键入 11 会被静默改成 10）',
  );
});

test('钳制行为：越界值落到后端允许的边界内，不再被截到更窄的旧值域', () => {
  const clamp = (v: number, r: { min: number; max: number }) => Math.min(r.max, Math.max(r.min, v));
  // 行高 2.8 在后端值域内，必须原样保留（旧实现会变成 2.5）
  assert.equal(clamp(2.8, TYPESET_DEFAULT_RANGES.lineHeight), 2.8);
  // 描边宽 11 同理（旧实现会变成 10）
  assert.equal(clamp(11, TYPESET_DEFAULT_RANGES.strokeWidth), 11);
  // 真正的越界值仍被钳到边界
  assert.equal(clamp(5, TYPESET_DEFAULT_RANGES.lineHeight), 3);
  assert.equal(clamp(-1, TYPESET_DEFAULT_RANGES.strokeWidth), 0);
  assert.equal(clamp(999, TYPESET_DEFAULT_RANGES.fontSize), 180);
});
