import type {
  WorkerFontAsset,
  WorkerInitMessage,
  WorkerOutboundMessage,
  WorkerRasterMessage,
} from './exportRaster.worker';
import type { ExportImageFormat, ExportPixelFormat, FontItem, PdfTextRun, RegionItem } from './types';
import type { TypesetPolicy } from './typesetPolicy';

export interface WorkerRasterTask {
  cleanUrl: string;
  rawUrl: string;
  forceRaw: boolean;
  pageNumber: number;
  regions: RegionItem[];
  fonts: FontItem[];
  imageFormat: ExportImageFormat;
  preferRawRgba?: boolean;
  includeText: boolean;
  opaqueWhiteBg: boolean;
  collectTextRuns: boolean;
  typesetPolicy: TypesetPolicy;
}

export interface WorkerRasterResult {
  bytes: Uint8Array;
  width: number;
  height: number;
  textRuns: PdfTextRun[];
  pixelFormat: ExportPixelFormat;
}

interface PendingJob {
  resolve: (result: WorkerRasterResult | 'need_raw') => void;
  reject: (err: Error) => void;
}

interface WorkerSlot {
  worker: Worker;
  busy: boolean;
  current: PendingJob | null;
}

export function supportsOffscreenExportWorker(): boolean {
  return (
    typeof Worker !== 'undefined' &&
    typeof OffscreenCanvas !== 'undefined' &&
    typeof createImageBitmap !== 'undefined' &&
    typeof FontFace !== 'undefined'
  );
}

const WORKER_INIT_TIMEOUT_MS = 3500;

function initSingleWorker(fontAssets: WorkerFontAsset[], signal?: AbortSignal): Promise<Worker> {
  if (signal?.aborted) return Promise.reject(new Error('导出已取消'));
  return new Promise((resolve, reject) => {
    let worker: Worker;
    try {
      worker = new Worker(new URL('./exportRaster.worker.ts', import.meta.url), { type: 'module' });
    } catch (err) {
      reject(err instanceof Error ? err : new Error(String(err)));
      return;
    }
    let settled = false;
    const timer = globalThis.setTimeout(() => {
      fail(new Error('导出 Worker 初始化超时'));
    }, WORKER_INIT_TIMEOUT_MS);
    const onAbort = () => fail(new Error('导出已取消'));
    const cleanup = () => {
      globalThis.clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      worker.onmessage = null;
      worker.onerror = null;
      worker.onmessageerror = null;
    };
    const fail = (err: Error) => {
      if (settled) return;
      settled = true;
      cleanup();
      worker.terminate();
      reject(err);
    };
    signal?.addEventListener('abort', onAbort, { once: true });
    worker.onerror = (ev) => fail(new Error(ev.message || '导出 Worker 启动失败'));
    worker.onmessageerror = () => fail(new Error('导出 Worker 消息解码失败'));
    worker.onmessage = (ev: MessageEvent<WorkerOutboundMessage>) => {
      const msg = ev.data;
      if (msg.type === 'ready') {
        if (settled) return;
        settled = true;
        cleanup();
        resolve(worker);
      } else if (msg.type === 'init_error') {
        fail(new Error(msg.message));
      }
    };
    // 每个 Worker 需要独立的 ArrayBuffer 副本，以便通过 Transferable 零拷贝送入
    const cloned = fontAssets.map((f) => ({ ...f, buffer: f.buffer.slice(0) }));
    const initMsg: WorkerInitMessage = { type: 'init', fonts: cloned };
    worker.postMessage(initMsg, cloned.map((f) => f.buffer));
  });
}

/** 有界 OffscreenCanvas Web Worker 池：支持并行光栅化、外置字体预注册与即时强中止 */
export class ExportWorkerPool {
  private readonly slots: WorkerSlot[];
  private readonly waiters: Array<{ resolve: (slot: WorkerSlot) => void; reject: (err: Error) => void }> = [];
  private nextJobId = 1;
  private disposed = false;

  private constructor(workers: Worker[]) {
    this.slots = workers.map((worker) => {
      const slot: WorkerSlot = { worker, busy: false, current: null };
      worker.onmessage = (ev: MessageEvent<WorkerOutboundMessage>) => this.onMessage(slot, ev.data);
      worker.onerror = (ev) => this.onWorkerError(slot, new Error(ev.message || '导出 Worker 运行异常'));
      worker.onmessageerror = () => this.onWorkerError(slot, new Error('导出 Worker 消息传输异常'));
      return slot;
    });
  }

  static async create(workerCount: number, fontAssets: WorkerFontAsset[], signal?: AbortSignal): Promise<ExportWorkerPool> {
    const count = Math.max(1, workerCount);
    const created: Worker[] = [];
    try {
      const workers = await Promise.all(
        Array.from({ length: count }, async () => {
          const w = await initSingleWorker(fontAssets, signal);
          created.push(w);
          return w;
        }),
      );
      if (signal?.aborted) {
        for (const w of workers) w.terminate();
        throw new Error('导出已取消');
      }
      return new ExportWorkerPool(workers);
    } catch (err) {
      for (const w of created) w.terminate();
      throw err;
    }
  }

  private acquire(): Promise<WorkerSlot> {
    if (this.disposed) return Promise.reject(new Error('导出已取消'));
    const idle = this.slots.find((s) => !s.busy);
    if (idle) {
      idle.busy = true;
      return Promise.resolve(idle);
    }
    return new Promise((resolve, reject) => {
      this.waiters.push({ resolve, reject });
    });
  }

  private release(slot: WorkerSlot) {
    slot.current = null;
    if (this.disposed) {
      slot.busy = false;
      return;
    }
    const next = this.waiters.shift();
    if (next) {
      next.resolve(slot);
    } else {
      slot.busy = false;
    }
  }

  private onMessage(slot: WorkerSlot, msg: WorkerOutboundMessage) {
    const pending = slot.current;
    if (!pending) return;
    this.release(slot);
    if (msg.type === 'need_raw') {
      pending.resolve('need_raw');
    } else if (msg.type === 'done') {
      pending.resolve({
        bytes: new Uint8Array(msg.buffer),
        width: msg.width,
        height: msg.height,
        textRuns: msg.textRuns,
        pixelFormat: msg.pixelFormat,
      });
    } else if (msg.type === 'error') {
      pending.reject(new Error(msg.message));
    }
  }

  private onWorkerError(slot: WorkerSlot, err: Error) {
    const pending = slot.current;
    this.release(slot);
    pending?.reject(err);
  }

  private runOnce(task: WorkerRasterTask): Promise<WorkerRasterResult | 'need_raw'> {
    return this.acquire().then((slot) => {
      if (this.disposed) {
        this.release(slot);
        return Promise.reject(new Error('导出已取消'));
      }
      const jobId = this.nextJobId++;
      return new Promise<WorkerRasterResult | 'need_raw'>((resolve, reject) => {
        slot.current = { resolve, reject };
        const msg: WorkerRasterMessage = { type: 'raster', jobId, ...task };
        slot.worker.postMessage(msg);
      });
    });
  }

  /** 光栅化单页；遇底图缺失/损坏先释放 Worker，经主线程串行确认后再以原图重派 */
  async rasterize(
    task: Omit<WorkerRasterTask, 'forceRaw'>,
    confirmRaw: () => Promise<boolean>,
    alreadyConfirmedRaw = false,
  ): Promise<WorkerRasterResult> {
    const first = await this.runOnce({ ...task, forceRaw: alreadyConfirmedRaw });
    if (first !== 'need_raw') return first;
    if (this.disposed) throw new Error('导出已取消');
    const accepted = await confirmRaw();
    if (!accepted || this.disposed) throw new Error('导出已取消');
    const retried = await this.runOnce({ ...task, forceRaw: true });
    if (retried === 'need_raw') throw new Error(`加载第 ${task.pageNumber} 页原图失败`);
    return retried;
  }

  terminate() {
    if (this.disposed) return;
    this.disposed = true;
    const cancelErr = new Error('导出已取消');
    for (const slot of this.slots) {
      const pending = slot.current;
      slot.current = null;
      slot.busy = false;
      slot.worker.onmessage = null;
      slot.worker.onerror = null;
      slot.worker.terminate();
      pending?.reject(cancelErr);
    }
    while (this.waiters.length > 0) {
      this.waiters.shift()?.reject(cancelErr);
    }
  }
}
