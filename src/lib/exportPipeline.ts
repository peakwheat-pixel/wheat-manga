import { customFontCssFamily } from './fontFamily';
import { rasterizePageToBytes } from './pageRasterizer';
import { api, nmCustomFontUrl, nmPageCleanUrl, nmPageRawUrl } from './tauri';
import { collectRequiredCustomFonts, preloadRegionFonts } from './textTypesetter';
import type { WorkerFontAsset } from './exportRaster.worker';
import { ExportWorkerPool, supportsOffscreenExportWorker } from './exportWorkerPool';
import type { ExportFormat, ExportImageFormat, ExportPixelFormat, FontItem, PageItem, PdfTextRun, RegionItem } from './types';
import type { TypesetPolicy } from './typesetPolicy';

const REGION_BATCH_SIZE = 150;
const PROGRESS_INTERVAL_MS = 100;

export interface ExportProgressState {
  text: string;
  /** 0..100 的进度百分比；null 表示阶段准备中（不确定进度） */
  percent: number | null;
}

export interface RunBookExportPagesParams {
  sessionId: string;
  pages: PageItem[];
  fonts: FontItem[];
  exportFormat: ExportFormat;
  imageFormat: ExportImageFormat;
  includeText: boolean;
  upscaleActive: boolean;
  upscaleFingerprint?: string;
  typesetPolicy: TypesetPolicy;
  confirmedRawIds: Set<string>;
  isCancelled: () => boolean;
  confirmFallback: (message: string) => Promise<boolean>;
  onProgress: (state: ExportProgressState) => void;
  /** 可选自定义 Worker 数量（测试可传入 0 强制走主线程路径） */
  workerCountOverride?: number;
  /** 注册即时中止回调：用户点击中止时可立即中断在途 fetch 与 Worker */
  onRegisterAbort?: (abortFn: (() => void) | null) => void;
}

/** 串行化并发确认弹窗，避免多个 Worker 同时触发原图回退时互相覆盖 Promise 导致挂起 */
export function createSerializedConfirmGate(
  confirmFallback: (message: string) => Promise<boolean>,
  isCancelled: () => boolean,
) {
  let chain: Promise<unknown> = Promise.resolve();
  return (message: string): Promise<boolean> => {
    const task = chain.then(async () => {
      if (isCancelled()) return false;
      return confirmFallback(message);
    });
    chain = task.catch(() => false);
    return task;
  };
}

export function resolveExportWorkerCount(upscaleActive: boolean, pageCount: number): number {
  if (upscaleActive || pageCount <= 1) return 1;
  const cores = typeof navigator !== 'undefined' ? navigator.hardwareConcurrency || 4 : 4;
  return Math.min(4, Math.max(2, Math.floor(cores / 2)), pageCount);
}

async function fetchRegionsInBatches(
  pages: PageItem[],
  isCancelled: () => boolean,
  onProgress: (state: ExportProgressState) => void,
): Promise<Map<string, RegionItem[]>> {
  const map = new Map<string, RegionItem[]>();
  for (let i = 0; i < pages.length; i += REGION_BATCH_SIZE) {
    if (isCancelled()) throw new Error('导出已取消');
    const slice = pages.slice(i, i + REGION_BATCH_SIZE);
    if (pages.length > REGION_BATCH_SIZE) {
      onProgress({ text: `正在准备气泡与排版数据（共 ${pages.length} 页）…`, percent: 0 });
    }
    const batch = await api.listPagesRegionsBatch(slice.map((p) => p.id));
    for (const p of slice) {
      map.set(p.id, batch[p.id] ?? []);
    }
  }
  return map;
}

async function loadCustomFontAssets(
  requiredFonts: FontItem[],
  signal: AbortSignal,
): Promise<WorkerFontAsset[]> {
  return Promise.all(
    requiredFonts.map(async (font) => {
      const res = await fetch(nmCustomFontUrl(font.filename), { signal });
      if (!res.ok) {
        throw new Error(`加载外置字体 "${font.name}" (${font.filename}) 失败 (${res.status})`);
      }
      return {
        family: customFontCssFamily(font),
        name: font.name,
        filename: font.filename,
        buffer: await res.arrayBuffer(),
      };
    }),
  );
}

function formatProgressText(completed: number, total: number, startedAt: number): string {
  const elapsedSec = (Date.now() - startedAt) / 1000;
  if (completed < 3 || elapsedSec < 0.5) {
    return `正在渲染并写入第 ${completed} / ${total} 页…`;
  }
  const rate = completed / elapsedSec;
  const remainSec = Math.max(0, Math.round((total - completed) / Math.max(rate, 0.01)));
  const eta = remainSec >= 60
    ? `${Math.floor(remainSec / 60)} 分 ${remainSec % 60} 秒`
    : `${remainSec} 秒`;
  return `正在导出第 ${completed} / ${total} 页（${rate.toFixed(1)} 页/秒，预计剩余 ${eta}）…`;
}

/** 并发流水线执行整书光栅化与上传：自动批量查气泡、预加载字体、优先走 OffscreenCanvas Worker 池 */
export async function runBookExportPages(params: RunBookExportPagesParams): Promise<void> {
  const {
    sessionId, pages, fonts, exportFormat, imageFormat, includeText,
    upscaleActive, upscaleFingerprint, typesetPolicy, confirmedRawIds,
    isCancelled, confirmFallback, onProgress, workerCountOverride, onRegisterAbort,
  } = params;

  const effectiveImageFormat: ExportImageFormat = exportFormat === 'pdf' ? 'jpeg' : imageFormat;
  const preferRawRgba =
    upscaleActive || effectiveImageFormat === 'webp_lossless'
    || effectiveImageFormat === 'jxl' || effectiveImageFormat === 'jxl_lossless';
  const rasterFormat: ExportImageFormat = preferRawRgba ? 'png' : effectiveImageFormat;
  const whiteBg = exportFormat === 'pdf' || effectiveImageFormat === 'jpeg';
  const collectTextRuns = exportFormat === 'pdf' && includeText;
  const overlapHint = includeText ? '译文可能与原文重叠。' : '';

  const abortController = new AbortController();
  let pool: ExportWorkerPool | null = null;
  const abortAll = () => {
    abortController.abort();
    pool?.terminate();
  };
  onRegisterAbort?.(abortAll);

  try {
    // 1. 批量预取气泡（关闭叠加译文时直接跳过全部气泡查询）
    const regionsByPage = includeText
      ? await fetchRegionsInBatches(pages, isCancelled, onProgress)
      : new Map<string, RegionItem[]>();

    // 2. 一次性收集并校验整书外置字体
    const allRegions: RegionItem[] = [];
    if (includeText) {
      for (const list of regionsByPage.values()) {
        for (const r of list) allRegions.push(r);
      }
    }
    const requiredFonts = includeText
      ? collectRequiredCustomFonts(allRegions, fonts, true, typesetPolicy)
      : [];

    // 3. 优先初始化 OffscreenCanvas Worker 池；超时或不支持环境透明回退主线程，绝不卡死
    const desiredWorkers = workerCountOverride ?? resolveExportWorkerCount(upscaleActive, pages.length);
    if (desiredWorkers > 0 && supportsOffscreenExportWorker()) {
      try {
        const fontAssets = requiredFonts.length > 0
          ? await loadCustomFontAssets(requiredFonts, abortController.signal)
          : [];
        if (isCancelled()) throw new Error('导出已取消');
        pool = await ExportWorkerPool.create(desiredWorkers, fontAssets, abortController.signal);
      } catch (err) {
        if (isCancelled() || abortController.signal.aborted) throw new Error('导出已取消');
        // 缺少外置字体属于硬错误，不降级掩盖
        if (err instanceof Error && err.message.includes('外置字体')) throw err;
        pool = null;
      }
    }

    if (!pool && includeText && requiredFonts.length > 0) {
      await preloadRegionFonts(allRegions, fonts, true, typesetPolicy);
    }

    const gatedConfirm = createSerializedConfirmGate(confirmFallback, isCancelled);
    const confirmPageRaw = async (page: PageItem): Promise<boolean> => {
      if (isCancelled()) return false;
      if (confirmedRawIds.has(page.id)) return true;
      const ok = await gatedConfirm(
        `第 ${page.page_index + 1} 页的擦除底图已损坏或不可读取。是否使用含原文的原图继续？${overlapHint}`,
      );
      if (ok) confirmedRawIds.add(page.id);
      return ok;
    };

    // 4. 有界并发流水线：渲染编码 + 异步上传重叠执行
    const concurrency = pool ? desiredWorkers : 1;
    const sharedMainCanvas = !pool && typeof document !== 'undefined' ? document.createElement('canvas') : undefined;
    let nextIdx = 0;
    let completed = 0;
    let firstError: unknown = null;
    const startedAt = Date.now();
    let lastProgressAt = 0;

    const emitProgress = (force = false) => {
      const now = Date.now();
      if (force || now - lastProgressAt >= PROGRESS_INTERVAL_MS) {
        lastProgressAt = now;
        const pct = pages.length > 0 ? Math.min(99, Math.floor((completed / pages.length) * 100)) : 0;
        onProgress({ text: formatProgressText(completed, pages.length, startedAt), percent: completed >= pages.length ? 100 : pct });
      }
    };
    onProgress({ text: `正在渲染第 0 / ${pages.length} 页…`, percent: 0 });

    const uploadPage = async (
      idx: number, page: PageItem, width: number, height: number,
      bytes: Uint8Array, textRuns: PdfTextRun[], pixelFormat?: ExportPixelFormat,
    ) => {
      if (isCancelled() || firstError) throw new Error('导出已取消');
      if (collectTextRuns) await api.setExportPageText(sessionId, idx, page.id, textRuns);
      if (isCancelled() || firstError) throw new Error('导出已取消');
      await api.appendExportPage(
        sessionId, idx, page.id, width, height, bytes,
        upscaleActive ? upscaleFingerprint : undefined, pixelFormat,
      );
    };

    const runLane = async () => {
      // 单通道内保持最多 1 个在途上传与下一页渲染重叠，严格控制背压与内存上限
      let pendingUpload: Promise<void> | null = null;
      while (!firstError && !isCancelled()) {
        const idx = nextIdx++;
        if (idx >= pages.length) break;
        const page = pages[idx];
        const regions = regionsByPage.get(page.id) ?? [];
        regionsByPage.delete(page.id);

        try {
          const result = pool
            ? await pool.rasterize(
                {
                  cleanUrl: `${nmPageCleanUrl(page.id, page.updated_at)}&require_clean=1`,
                  rawUrl: nmPageRawUrl(page.id),
                  pageNumber: page.page_index + 1,
                  regions, fonts, imageFormat: rasterFormat, preferRawRgba,
                  includeText, opaqueWhiteBg: whiteBg, collectTextRuns, typesetPolicy,
                },
                () => confirmPageRaw(page),
                confirmedRawIds.has(page.id),
              )
            : await rasterizePageToBytes(
                page, regions, fonts, rasterFormat, includeText, whiteBg,
                () => confirmPageRaw(page),
                typesetPolicy,
                { collectTextRuns, canvas: sharedMainCanvas, skipFontPreload: true, preferRawRgba, signal: abortController.signal },
              );

          if (pendingUpload) {
            await pendingUpload;
            pendingUpload = null;
          }
          if (firstError || isCancelled()) break;

          pendingUpload = uploadPage(
            idx, page, result.width, result.height, result.bytes, result.textRuns, result.pixelFormat,
          ).then(() => {
            completed += 1;
            emitProgress(completed === pages.length);
          });
        } catch (err) {
          if (!firstError) {
            firstError = err;
            abortAll();
          }
          break;
        }
      }
      if (pendingUpload) {
        try {
          await pendingUpload;
        } catch (err) {
          if (!firstError) {
            firstError = err;
            abortAll();
          }
        }
      }
    };

    await Promise.all(Array.from({ length: concurrency }, () => runLane()));
    if (firstError) throw firstError;
    if (isCancelled()) throw new Error('导出已取消');
  } finally {
    onRegisterAbort?.(null);
    abortAll();
  }
}
