import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createSerializedSaver } from '../../src/lib/serializedSaver.ts';

test('reading_state_saves_are_serialized', async () => {
  const saved: number[] = [];
  let finishInFlight: (() => void) | null = null;
  const errors: unknown[] = [];
  const state = { current_page_index: 1 };
  const saver = createSerializedSaver<number>(
    (value) => new Promise<void>((resolve) => { saved.push(value); finishInFlight = resolve; }),
    (err) => { errors.push(err); },
  );

  // 连续调用三次，模拟快速翻页；mock IPC 由测试手动放行，不再有「先发后至」
  const first = saver.request(() => state.current_page_index);
  state.current_page_index = 2;
  const second = saver.request(() => state.current_page_index);
  state.current_page_index = 3;
  const third = saver.request(() => state.current_page_index);

  assert.deepEqual(saved, [1], '同一时刻只能有一个保存在途');
  finishInFlight!();
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(saved, [1, 3], '排队期间合并为一次，且发送的是最新值');
  finishInFlight!();
  await Promise.all([first, second, third]);
  assert.equal(saved.at(-1), 3, '最后一次落库的参数是最终状态');
  assert.deepEqual(errors, []);
});

test('serialized saver keeps draining after a failed save', async () => {
  const attempts: number[] = [];
  const errors: unknown[] = [];
  let failNext = true;
  const saver = createSerializedSaver<number>(async (value) => {
    attempts.push(value);
    if (failNext) {
      failNext = false;
      throw new Error('db locked');
    }
  }, (err) => { errors.push(err); });

  const state = { current_page_index: 1 };
  const first = saver.request(() => state.current_page_index);
  state.current_page_index = 2;
  const second = saver.request(() => state.current_page_index);
  await Promise.all([first, second]);

  assert.deepEqual(attempts, [1, 2], '保存失败不阻塞队列，后续保存照常发出');
  assert.equal(errors.length, 1);
});
