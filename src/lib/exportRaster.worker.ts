/// <reference lib="webworker" />
import { drawPageRegionsOnCanvas } from './canvasTypesetDraw';
import { validateExportCanvasSize } from './exportPageBitmap';
import type { ExportImageFormat, ExportPixelFormat, FontItem, PdfTextRun, RegionItem } from './types';
import type { TypesetPolicy } from './typesetPolicy';

export interface WorkerFontAsset {
  family: string;
  name: string;
  filename: string;
  buffer: ArrayBuffer;
}

export interface WorkerInitMessage {
  type: 'init';
  fonts: WorkerFontAsset[];
}

export interface WorkerRasterMessage {
  type: 'raster';
  jobId: number;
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

export type WorkerOutboundMessage =
  | { type: 'ready' }
  | { type: 'init_error'; message: string }
  | { type: 'need_raw'; jobId: number }
  | { type: 'done'; jobId: number; buffer: ArrayBuffer; width: number; height: number; textRuns: PdfTextRun[]; pixelFormat: ExportPixelFormat }
  | { type: 'error'; jobId: number; message: string };

const SHRINK_CANVAS_PIXELS = 4_000_000;
const MAX_RAW_RGBA_BYTES = 60 * 1024 * 1024;
const workerScope = self as unknown as DedicatedWorkerGlobalScope;
let sharedCanvas: OffscreenCanvas | null = null;

async function handleInit(fonts: WorkerFontAsset[]) {
  try {
    const fontSet = (workerScope as unknown as { fonts?: FontFaceSet }).fonts;
    if (fonts.length > 0 && !fontSet) {
      throw new Error('当前 Worker 环境不支持自定义字体注册');
    }
    if (fontSet) {
      await Promise.all(
        fonts.map(async (item) => {
          const face = new FontFace(item.family, item.buffer);
          const loaded = await face.load();
          fontSet.add(loaded);
        }),
      );
      await fontSet.ready;
    }
    workerScope.postMessage({ type: 'ready' } satisfies WorkerOutboundMessage);
  } catch (err) {
    workerScope.postMessage({
      type: 'init_error',
      message: err instanceof Error ? err.message : String(err),
    } satisfies WorkerOutboundMessage);
  }
}

async function decodePageBitmap(msg: WorkerRasterMessage): Promise<ImageBitmap | 'need_raw'> {
  if (!msg.forceRaw) {
    const clean = await fetch(msg.cleanUrl, { cache: 'no-store' });
    if (clean.ok) {
      const blob = await clean.blob();
      try {
        return await createImageBitmap(blob);
      } catch {
        return 'need_raw';
      }
    }
    if (clean.status === 409) {
      return 'need_raw';
    }
    throw new Error(`加载第 ${msg.pageNumber} 页底图失败 (${clean.status})`);
  }
  const raw = await fetch(msg.rawUrl);
  if (!raw.ok) {
    throw new Error(`加载第 ${msg.pageNumber} 页原图失败 (${raw.status})`);
  }
  return createImageBitmap(await raw.blob());
}

async function handleRaster(msg: WorkerRasterMessage) {
  try {
    const loaded = await decodePageBitmap(msg);
    if (loaded === 'need_raw') {
      workerScope.postMessage({ type: 'need_raw', jobId: msg.jobId } satisfies WorkerOutboundMessage);
      return;
    }
    const bitmap = loaded;
    let shouldShrink = false;
    try {
      validateExportCanvasSize(bitmap.width, bitmap.height, msg.pageNumber);
      shouldShrink = bitmap.width * bitmap.height > SHRINK_CANVAS_PIXELS;
      if (!sharedCanvas) {
        sharedCanvas = new OffscreenCanvas(bitmap.width, bitmap.height);
      } else {
        sharedCanvas.width = bitmap.width;
        sharedCanvas.height = bitmap.height;
      }
      const ctx = sharedCanvas.getContext('2d');
      if (!ctx) throw new Error('Worker OffscreenCanvas 2D 上下文初始化失败');
      if (msg.opaqueWhiteBg) {
        ctx.fillStyle = '#ffffff';
        ctx.fillRect(0, 0, bitmap.width, bitmap.height);
      } else {
        ctx.clearRect(0, 0, bitmap.width, bitmap.height);
      }
      ctx.drawImage(bitmap, 0, 0);

      const textRuns: PdfTextRun[] = [];
      if (msg.includeText) {
        drawPageRegionsOnCanvas(
          ctx,
          msg.regions,
          bitmap.width,
          bitmap.height,
          msg.fonts,
          msg.collectTextRuns ? textRuns : undefined,
          msg.typesetPolicy,
        );
      }

      const rawRgbaBytes = bitmap.width * bitmap.height * 4;
      if (msg.preferRawRgba && rawRgbaBytes > 0 && rawRgbaBytes <= MAX_RAW_RGBA_BYTES) {
        const imgData = ctx.getImageData(0, 0, bitmap.width, bitmap.height);
        const buffer = imgData.data.buffer;
        const out: WorkerOutboundMessage = {
          type: 'done',
          jobId: msg.jobId,
          buffer,
          width: bitmap.width,
          height: bitmap.height,
          textRuns,
          pixelFormat: 'rgba8',
        };
        workerScope.postMessage(out, [buffer]);
        return;
      }

      const mime =
        msg.imageFormat === 'jpeg'
          ? 'image/jpeg'
          : msg.imageFormat === 'webp'
            ? 'image/webp'
            : 'image/png';
      const quality = msg.imageFormat === 'jpeg' ? 0.92 : msg.imageFormat === 'webp' ? 0.9 : undefined;
      const blob = await sharedCanvas.convertToBlob(quality === undefined ? { type: mime } : { type: mime, quality });
      const buffer = await blob.arrayBuffer();
      const out: WorkerOutboundMessage = {
        type: 'done',
        jobId: msg.jobId,
        buffer,
        width: bitmap.width,
        height: bitmap.height,
        textRuns,
        pixelFormat: 'encoded',
      };
      workerScope.postMessage(out, [buffer]);
    } finally {
      bitmap.close();
      if (shouldShrink && sharedCanvas) {
        sharedCanvas.width = 1;
        sharedCanvas.height = 1;
      }
    }
  } catch (err) {
    workerScope.postMessage({
      type: 'error',
      jobId: msg.jobId,
      message: err instanceof Error ? err.message : String(err),
    } satisfies WorkerOutboundMessage);
  }
}

workerScope.onmessage = (event: MessageEvent<WorkerInitMessage | WorkerRasterMessage>) => {
  const data = event.data;
  if (data.type === 'init') {
    void handleInit(data.fonts);
  } else if (data.type === 'raster') {
    void handleRaster(data);
  }
};
