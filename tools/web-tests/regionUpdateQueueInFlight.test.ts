// 排队保存的回归（node --test，直接运行 TypeScript 源码）：保存还没返回时到达的修改不能靠「下一次编辑」才提交。
// 修复 NM-054 时 drainQueue 改成了只遍历开始时的快照，在途期间入队的条目会留在队列里；用户在这期间翻页或关掉工作台，
// 这条修改就被判成「已无处可写」而丢弃。这里固定住：它必须在同一次排空里接着提交。
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { drainQueue } from '../../src/components/workbench/regionUpdateQueue.ts';

const tick = () => new Promise<void>((resolve) => { setTimeout(resolve, 0); });

test('保存在途期间入队的另一条修改，在同一次排空里接着提交', async () => {
  const queue = new Map<string, string>([['a', 'A']]);
  const submitted: string[] = [];
  const done = drainQueue(queue, async (item) => {
    submitted.push(item);
    // 第一条还在保存：这时用户改了另一个气泡（只入队一次，就像真实的一次编辑）
    if (item === 'A') queue.set('b', 'B');
    await tick();
    return 'saved';
  });
  assert.deepEqual(submitted, ['A'], '前一条没写完时不并发发出后一条');
  await done;
  assert.deepEqual(submitted, ['A', 'B'], '前一条写完后，在途期间入队的修改紧接着提交');
  assert.equal(queue.size, 0, '排空结束后队列里不剩东西');
});

test('保存在途期间同一个气泡又被改了一次：旧草稿不提交，提交的是新草稿', async () => {
  const queue = new Map<string, { v: number }>([['a', { v: 1 }]]);
  const submitted: number[] = [];
  await drainQueue(queue, async (item) => {
    submitted.push(item.v);
    if (item.v === 1) queue.set('a', { v: 2 });
    await tick();
    return 'saved';
  });
  assert.deepEqual(submitted, [1, 2]);
  assert.equal(queue.size, 0);
});

test('保存失败的条目在同一次排空里不会被反复尝试（否则会变成死循环）', async () => {
  const queue = new Map<string, string>([['a', 'A']]);
  let attempts = 0;
  const failures = await drainQueue(queue, async () => {
    attempts += 1;
    throw new Error('版本冲突');
  });
  assert.equal(attempts, 1, '失败一次就停下，等下一次编辑再重试');
  assert.equal(failures.length, 1);
  assert.deepEqual([...queue.keys()], ['a'], '失败的条目留在队列里');
});

test('失败的条目之后被新草稿替换时，新草稿在同一次排空里提交，失败仍照常报告', async () => {
  const queue = new Map<string, { v: number }>([['a', { v: 1 }], ['b', { v: 10 }]]);
  const submitted: number[] = [];
  const failures = await drainQueue(queue, async (item) => {
    submitted.push(item.v);
    if (item.v === 1) {
      queue.set('a', { v: 2 });
      throw new Error('写入失败');
    }
    return 'saved';
  });
  assert.deepEqual(submitted, [1, 10, 2], '旧草稿失败、另一条照常提交、替换它的新草稿接着提交');
  assert.equal(failures.length, 1);
  assert.equal(failures[0].item.v, 1, '报告的是失败的那条旧草稿');
  assert.equal(queue.size, 0);
});
