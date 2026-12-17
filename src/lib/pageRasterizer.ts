import { nmPageCleanUrl, nmPageRawUrl } from './tauri';
import { loadExportPageBitmap, MAX_EXPORT_CANVAS_PIXELS, MAX_EXPORT_CANVAS_SIDE, validateExportCanvasSize } from './exportPageBitmap';
import { drawPageRegionsOnCanvas, preloadRegionFonts } from './textTypesetter';
import { DEFAULT_TYPESET_POLICY, type TypesetPolicy } from './typesetPolicy';
import type { ExportImageFormat, ExportPixelFormat, FontItem, PageItem, PdfTextRun, RegionItem } from './types';

export { MAX_EXPORT_CANVAS_PIXELS, MAX_EXPORT_CANVAS_SIDE, validateExportCanvasSize };

const SHRINK_CANVAS_PIXELS = 4_000_000;
const MAX_RAW_RGBA_BYTES = 60 * 1024 * 1024;

export interface RasterizePageOptions {
  /** 是否采集 PDF 透明检索文本层（ZIP / 独立图片导出时关闭以跳过全书字形投影计算） */
  collectTextRuns?: boolean;
  /** 可复用的主线程画布实例 */
  canvas?: HTMLCanvasElement;
  /** 导出前已批量预加载外置字体时跳过逐页检查 */
  skipFontPreload?: boolean;
  /** 需要后端编码（无损 WebP / 超分）时优先直出 RGBA8 像素，避免无意义的 PNG 压解往返 */
  preferRawRgba?: boolean;
  signal?: AbortSignal;
}

/** 复用工作台唯一 Canvas 排版引擎将单页光栅化并可选捕获精确文本布局快照 */
export async function rasterizePageToBytes(
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  imageFormat: ExportImageFormat,
  includeText: boolean,
  opaqueWhiteBg: boolean,
  confirmRaw: () => Promise<boolean>,
  typesetPolicy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
  options?: RasterizePageOptions,
): Promise<{ bytes: Uint8Array; width: number; height: number; textRuns: PdfTextRun[]; pixelFormat?: ExportPixelFormat }> {
  const collectTextRuns = options?.collectTextRuns ?? true;
  const bitmap = await loadExportPageBitmap({
    cleanUrl: `${nmPageCleanUrl(page.id, page.updated_at)}&require_clean=1`,
    rawUrl: nmPageRawUrl(page.id),
    pageNumber: page.page_index + 1,
    confirmRaw,
    signal: options?.signal,
  });

  const canvas = options?.canvas ?? document.createElement('canvas');
  let shouldShrink = false;
  try {
    if (includeText && !options?.skipFontPreload) {
      await preloadRegionFonts(regions, fonts, true, typesetPolicy);
    }

    validateExportCanvasSize(bitmap.width, bitmap.height, page.page_index + 1);
    shouldShrink = bitmap.width * bitmap.height > SHRINK_CANVAS_PIXELS;
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('浏览器 2D Canvas 上下文初始化失败');
    if (opaqueWhiteBg) {
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    } else {
      ctx.clearRect(0, 0, canvas.width, canvas.height);
    }
    ctx.drawImage(bitmap, 0, 0);

    const textRuns: PdfTextRun[] = [];
    if (includeText) {
      drawPageRegionsOnCanvas(
        ctx, regions, bitmap.width, bitmap.height, fonts,
        collectTextRuns ? textRuns : undefined, typesetPolicy,
      );
    }

    const rawRgbaBytes = bitmap.width * bitmap.height * 4;
    if (options?.preferRawRgba && rawRgbaBytes > 0 && rawRgbaBytes <= MAX_RAW_RGBA_BYTES) {
      const data = ctx.getImageData(0, 0, bitmap.width, bitmap.height).data;
      const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      return { bytes, width: bitmap.width, height: bitmap.height, textRuns, pixelFormat: 'rgba8' };
    }

    const mime =
      imageFormat === 'jpeg'
        ? 'image/jpeg'
        : imageFormat === 'webp'
          ? 'image/webp'
          : 'image/png';
    const quality = imageFormat === 'jpeg' ? 0.92 : imageFormat === 'webp' ? 0.9 : undefined;

    const outBlob = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error('导出画布编码图像失败'))),
        mime,
        quality,
      );
    });
    const bytes = new Uint8Array(await outBlob.arrayBuffer());
    return { bytes, width: bitmap.width, height: bitmap.height, textRuns, pixelFormat: 'encoded' };
  } finally {
    bitmap.close();
    if (shouldShrink) {
      canvas.width = 1;
      canvas.height = 1;
    }
  }
}
