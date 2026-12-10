import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createLatestRunner } from '../../src/lib/latestRequest.ts';

test('load_chapters_ignores_stale_response', async () => {
  const runLatest = createLatestRunner();
  let chapters: string[] = [];
  const pending = new Map<string, (list: string[]) => void>();
  const fetchChapters = (bookId: string) => new Promise<string[]>((resolve) => pending.set(bookId, resolve));
  // 与 BookDetailModal.loadChapters 相同的写法：只有最新一次请求的结果才写入 state
  const loadChapters = async (bookId: string) => {
    const result = await runLatest(() => fetchChapters(bookId));
    if (result?.ok) chapters = result.value;
  };

  const first = loadChapters('book-a');
  const second = loadChapters('book-b');
  // 先发起的 book-a 后返回
  pending.get('book-b')!(['b1', 'b2']);
  await second;
  pending.get('book-a')!(['a1']);
  await first;

  assert.deepEqual(chapters, ['b1', 'b2'], '先发后至的旧响应不得覆盖，最终 state 是后发起那次的结果');
});

test('latest runner reports the newest result and drops the stale one', async () => {
  const runLatest = createLatestRunner();
  const slow = () => new Promise<string>((resolve) => setTimeout(() => resolve('slow'), 20));
  const fail = () => new Promise<never>((_, reject) => setTimeout(() => reject(new Error('boom')), 0));

  const older = runLatest(slow);
  const newest = runLatest(fail);
  assert.deepEqual(await newest, { ok: false, error: new Error('boom') }, '最新一次的失败要如实返回');
  assert.equal(await older, null, '过期任务的结果被丢弃');
});
