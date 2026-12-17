import { afterEach, expect, it, vi } from 'vitest';
import {
  createSerializedConfirmGate,
  resolveExportWorkerCount,
  runBookExportPages,
} from '@/lib/exportPipeline';
import { rasterizePageToBytes } from '@/lib/pageRasterizer';
import { api } from '@/lib/tauri';
import { DEFAULT_TYPESET_POLICY } from '@/lib/typesetPolicy';
import type { PageItem, RegionItem } from '@/lib/types';

vi.mock('@/lib/tauri', () => ({
  nmCustomFontUrl: (name: string) => `http://nm.localhost/font/${name}`,
  nmPageCleanUrl: (id: string, v: string) => `http://nm.localhost/page/${id}/clean?v=${v}`,
  nmPageRawUrl: (id: string) => `http://nm.localhost/page/${id}/raw`,
  api: {
    listPagesRegionsBatch: vi.fn(),
    setExportPageText: vi.fn(),
    appendExportPage: vi.fn(),
  },
}));

vi.mock('@/lib/pageRasterizer', () => ({
  rasterizePageToBytes: vi.fn(),
}));

afterEach(() => {
  vi.resetAllMocks();
});

const makePage = (idx: number): PageItem => ({
  id: `p-${idx}`,
  book_id: 'b-1',
  chapter_id: null,
  page_index: idx,
  rel_path: `${idx}.png`,
  width: 800,
  height: 1200,
  is_webtoon_strip: false,
  status: 'done',
  translate_status: 'done',
  inpaint_status: 'done',
  error_stage: null,
  error_message: null,
  page_locked: false,
  is_trashed: false,
  clean_image_path: `cache/clean/b-1/p-${idx}.png`,
  clean_file_missing: false,
  updated_at: '1',
});

it('createSerializedConfirmGate 并发触发确认时严格串行排队，拒绝后立即中止后续请求', async () => {
  let active = 0;
  let maxActive = 0;
  let cancelled = false;
  const seen: string[] = [];
  const gate = createSerializedConfirmGate(
    async (msg) => {
      active += 1;
      maxActive = Math.max(maxActive, active);
      seen.push(msg);
      await new Promise((r) => setTimeout(r, 15));
      active -= 1;
      if (msg === 'second') {
        cancelled = true;
        return false;
      }
      return true;
    },
    () => cancelled,
  );

  const [r1, r2, r3] = await Promise.all([gate('first'), gate('second'), gate('third')]);
  expect(maxActive).toBe(1);
  expect([r1, r2, r3]).toEqual([true, false, false]);
  expect(seen).toEqual(['first', 'second']);
});

it('resolveExportWorkerCount 在启用超分或单页时强制降为 1，普通长卷限制在 2..4 之间', () => {
  expect(resolveExportWorkerCount(true, 100)).toBe(1);
  expect(resolveExportWorkerCount(false, 1)).toBe(1);
  const count = resolveExportWorkerCount(false, 200);
  expect(count).toBeGreaterThanOrEqual(2);
  expect(count).toBeLessThanOrEqual(4);
});

it('ZIP 导出批量查气泡且关闭 PDF 文本层采集，关闭叠加译文时零查气泡', async () => {
  const pages = [makePage(0), makePage(1), makePage(2)];
  vi.mocked(api.listPagesRegionsBatch).mockResolvedValue({
    'p-0': [{ id: 'r0', page_id: 'p-0', translated_text: '测试' } as RegionItem],
    'p-1': [],
    'p-2': [],
  });
  vi.mocked(api.appendExportPage).mockResolvedValue();
  vi.mocked(rasterizePageToBytes).mockResolvedValue({
    bytes: new Uint8Array([1, 2, 3]),
    width: 800,
    height: 1200,
    textRuns: [],
  });

  await runBookExportPages({
    sessionId: 's-1',
    pages,
    fonts: [],
    exportFormat: 'zip',
    imageFormat: 'webp',
    includeText: true,
    upscaleActive: false,
    typesetPolicy: DEFAULT_TYPESET_POLICY,
    confirmedRawIds: new Set(),
    isCancelled: () => false,
    confirmFallback: async () => true,
    onProgress: () => {},
    workerCountOverride: 0,
  });

  expect(api.listPagesRegionsBatch).toHaveBeenCalledTimes(1);
  expect(api.listPagesRegionsBatch).toHaveBeenCalledWith(['p-0', 'p-1', 'p-2']);
  expect(api.setExportPageText).not.toHaveBeenCalled();
  expect(api.appendExportPage).toHaveBeenCalledTimes(3);
  for (const call of vi.mocked(rasterizePageToBytes).mock.calls) {
    expect(call[8]?.collectTextRuns).toBe(false);
    expect(call[8]?.skipFontPreload).toBe(true);
  }

  vi.mocked(api.listPagesRegionsBatch).mockClear();
  await runBookExportPages({
    sessionId: 's-2',
    pages,
    fonts: [],
    exportFormat: 'zip',
    imageFormat: 'webp',
    includeText: false,
    upscaleActive: false,
    typesetPolicy: DEFAULT_TYPESET_POLICY,
    confirmedRawIds: new Set(),
    isCancelled: () => false,
    confirmFallback: async () => true,
    onProgress: () => {},
    workerCountOverride: 0,
  });
  expect(api.listPagesRegionsBatch).not.toHaveBeenCalled();
});

it('webp_lossless 走 RGBA8 快路径，PDF 强制锁定 JPEG 直通', async () => {
  const pages = [makePage(0)];
  vi.mocked(api.appendExportPage).mockResolvedValue();
  vi.mocked(rasterizePageToBytes).mockResolvedValue({
    bytes: new Uint8Array([1, 2, 3, 4]),
    width: 1,
    height: 1,
    textRuns: [],
    pixelFormat: 'rgba8',
  });

  await runBookExportPages({
    sessionId: 's-cbz',
    pages,
    fonts: [],
    exportFormat: 'cbz',
    imageFormat: 'webp_lossless',
    includeText: false,
    upscaleActive: false,
    typesetPolicy: DEFAULT_TYPESET_POLICY,
    confirmedRawIds: new Set(),
    isCancelled: () => false,
    confirmFallback: async () => true,
    onProgress: () => {},
    workerCountOverride: 0,
  });

  const lastRaster = vi.mocked(rasterizePageToBytes).mock.calls.at(-1);
  expect(lastRaster?.[8]?.preferRawRgba).toBe(true);
  expect(vi.mocked(api.appendExportPage).mock.calls.at(-1)?.[7]).toBe('rgba8');

  vi.mocked(rasterizePageToBytes).mockResolvedValue({
    bytes: new Uint8Array([0xff, 0xd8]),
    width: 1,
    height: 1,
    textRuns: [],
    pixelFormat: 'encoded',
  });
  await runBookExportPages({
    sessionId: 's-pdf',
    pages,
    fonts: [],
    exportFormat: 'pdf',
    imageFormat: 'webp_lossless',
    includeText: false,
    upscaleActive: false,
    typesetPolicy: DEFAULT_TYPESET_POLICY,
    confirmedRawIds: new Set(),
    isCancelled: () => false,
    confirmFallback: async () => true,
    onProgress: () => {},
    workerCountOverride: 0,
  });
  const pdfRaster = vi.mocked(rasterizePageToBytes).mock.calls.at(-1);
  expect(pdfRaster?.[3]).toBe('jpeg');
  expect(pdfRaster?.[5]).toBe(true);
  expect(pdfRaster?.[8]?.preferRawRgba).toBe(false);

  for (const jxlFmt of ['jxl', 'jxl_lossless'] as const) {
    vi.mocked(rasterizePageToBytes).mockResolvedValue({
      bytes: new Uint8Array([9, 8, 7, 255]),
      width: 1,
      height: 1,
      textRuns: [],
      pixelFormat: 'rgba8',
    });
    await runBookExportPages({
      sessionId: `s-${jxlFmt}`,
      pages,
      fonts: [],
      exportFormat: 'cbz',
      imageFormat: jxlFmt,
      includeText: false,
      upscaleActive: false,
      typesetPolicy: DEFAULT_TYPESET_POLICY,
      confirmedRawIds: new Set(),
      isCancelled: () => false,
      confirmFallback: async () => true,
      onProgress: () => {},
      workerCountOverride: 0,
    });
    const jxlRaster = vi.mocked(rasterizePageToBytes).mock.calls.at(-1);
    expect(jxlRaster?.[8]?.preferRawRgba).toBe(true);
    expect(vi.mocked(api.appendExportPage).mock.calls.at(-1)?.[7]).toBe('rgba8');
  }
});
