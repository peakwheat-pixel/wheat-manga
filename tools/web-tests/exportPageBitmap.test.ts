import assert from 'node:assert/strict';
import { test, type TestContext } from 'node:test';
import { loadExportPageBitmap } from '../../src/lib/exportPageBitmap.ts';

const options = { cleanUrl: '/clean?require_clean=1', rawUrl: '/raw', pageNumber: 4 };
const bitmap = { width: 8, height: 8 } as ImageBitmap;

// Node.js 没有 Canvas 位图解码接口。
Object.defineProperty(globalThis, 'createImageBitmap', {
  configurable: true, writable: true, value: async () => bitmap,
});

function mockImageRequests(t: TestContext, cleanStatus: number, cleanDecodes = true) {
  const events: string[] = [];
  t.mock.method(globalThis, 'fetch', async (url: string) => {
    const clean = url === options.cleanUrl;
    events.push(clean ? '底图请求' : '原图请求');
    return new Response(clean && !cleanDecodes ? 'bad' : 'good', { status: clean ? cleanStatus : 200 });
  });
  t.mock.method(globalThis, 'createImageBitmap', async (blob: Blob) => {
    if (await blob.text() === 'bad') throw new Error('decode');
    return bitmap;
  });
  const confirmRaw = (allowed: boolean) => async () => {
    events.push('用户确认');
    return allowed;
  };
  return { events, confirmRaw };
}

test('底图可解码时直接导出且不请求原图', async (t) => {
  const { events, confirmRaw } = mockImageRequests(t, 200);
  assert.equal(await loadExportPageBitmap({ ...options, confirmRaw: confirmRaw(false) }), bitmap);
  assert.deepEqual(events, ['底图请求']);
});

test('协议报告底图缺失时，拒绝回退就不请求原图', async (t) => {
  const { events, confirmRaw } = mockImageRequests(t, 409);
  await assert.rejects(loadExportPageBitmap({ ...options, confirmRaw: confirmRaw(false) }), /导出已取消/);
  assert.deepEqual(events, ['底图请求', '用户确认']);
});

test('返回底图但像素无法解码时，确认后才请求原图', async (t) => {
  const { events, confirmRaw } = mockImageRequests(t, 200, false);
  assert.equal(await loadExportPageBitmap({ ...options, confirmRaw: confirmRaw(true) }), bitmap);
  assert.deepEqual(events, ['底图请求', '用户确认', '原图请求']);
});

test('页面本身读取失败会报错', async (t) => {
  const { events, confirmRaw } = mockImageRequests(t, 404);
  await assert.rejects(loadExportPageBitmap({ ...options, confirmRaw: confirmRaw(true) }), /加载第 4 页底图失败/);
  assert.deepEqual(events, ['底图请求']);
});
