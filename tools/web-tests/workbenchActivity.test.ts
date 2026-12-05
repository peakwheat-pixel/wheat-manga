// 工作台活动状态的回归测试（node --test，直接运行 TypeScript 源码）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { currentActivity, setActivity, whenIdle } from '../../src/lib/workbenchActivity.ts';

test('空闲时 whenIdle 立即完成', async () => {
  setActivity(null);
  await whenIdle();
});

// 审计 P1-X 修复的副作用：属性输入框失焦会先触发保存，随后到达的「重译 / 重擦」点击不得被静默丢弃
test('保存进行中时排队，保存结束后才继续', async () => {
  setActivity('saving');
  let continued = false;
  const pending = whenIdle().then(() => {
    continued = true;
  });
  await new Promise((resolve) => setTimeout(resolve, 20));
  assert.equal(continued, false, '保存未结束不得继续');
  assert.equal(currentActivity(), 'saving');
  setActivity(null);
  await pending;
  assert.equal(continued, true, '保存结束后排队的工作必须继续');
});

test('活动从一个切换到另一个时仍然等待，直到真正空闲', async () => {
  setActivity('saving');
  const order: string[] = [];
  const pending = whenIdle().then(() => order.push('idle'));
  setActivity('region');
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual(order, [], '仍在活动中不得继续');
  setActivity(null);
  await pending;
  assert.deepEqual(order, ['idle']);
});
