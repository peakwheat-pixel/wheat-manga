// 校对文本回填的回归测试：单页失败不中断并列出失败页（NM-060）、整书逐页读取限并发（NM-058）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { mapWithLimit } from '../../src/lib/mapWithLimit.ts';
import { applyTextImportPageByPage, describeTextImportFailure } from '../../src/lib/textImportApply.ts';

test('import continues past a failed page：第二页失败时其余页仍然回填，失败页被记下', async () => {
  const written: string[] = [];
  const result = await applyTextImportPageByPage(['p1', 'p2', 'p3', 'p4'].map((pageId) => ({
    pageId,
    apply: async () => {
      if (pageId === 'p2') throw new Error('该页已由流水线更新');
      written.push(pageId);
    },
  })));
  assert.deepEqual(written, ['p1', 'p3', 'p4'], '失败之后的页继续处理');
  assert.deepEqual(result.okPageIds, ['p1', 'p3', 'p4']);
  assert.deepEqual(result.failed, [{ pageId: 'p2', error: 'Error: 该页已由流水线更新' }]);
});

test('import reports success when every page is written', async () => {
  const result = await applyTextImportPageByPage([
    { pageId: 'p1', apply: async () => undefined },
    { pageId: 'p2', apply: async () => undefined },
  ]);
  assert.deepEqual(result.okPageIds, ['p1', 'p2']);
  assert.deepEqual(result.failed, []);
});

test('import notice names the failed pages', () => {
  const text = describeTextImportFailure({ okPages: 2, failedPages: ['2'], firstError: 'Error: 该页已由流水线更新' });
  assert.match(text, /成功 2 页/);
  assert.match(text, /失败 1 页/);
  assert.match(text, /第 2 页/, '提示里列出失败的页');
  assert.match(text, /该页已由流水线更新/);
  const several = describeTextImportFailure({ okPages: 0, failedPages: ['2', '5', '9'], firstError: null });
  assert.match(several, /失败 3 页（第 2、5、9 页）/);
});

test('mapWithLimit keeps at most `limit` requests in flight and preserves order', async () => {
  let inFlight = 0;
  let peak = 0;
  const pages = Array.from({ length: 300 }, (_, i) => ({ id: `p${i}` }));
  const lists = await mapWithLimit(pages, 8, async (page) => {
    inFlight += 1;
    peak = Math.max(peak, inFlight);
    await new Promise<void>((resolve) => setTimeout(resolve, 1));
    inFlight -= 1;
    return [page.id];
  });
  assert.ok(peak <= 8, `并发峰值 ${peak} 不得超过上限`);
  assert.ok(peak > 1, '确实是并发读取');
  assert.equal(lists.length, 300);
  assert.deepEqual(lists[0], ['p0']);
  assert.deepEqual(lists[299], ['p299'], '结果顺序与页序一致');
});

test('mapWithLimit still rejects when a load fails, like Promise.all', async () => {
  await assert.rejects(
    () => mapWithLimit([1, 2, 3], 2, async (n) => {
      if (n === 2) throw new Error('读取失败');
      return n;
    }),
    /读取失败/,
  );
  assert.deepEqual(await mapWithLimit([], 8, async () => 0), []);
});
