import { nmPageCleanUrl, nmPageRawUrl } from './tauri';
import { loadExportPageBitmap, MAX_EXPORT_CANVAS_PIXELS, MAX_EXPORT_CANVAS_SIDE, validateExportCanvasSize } from './exportPageBitmap';

export { MAX_EXPORT_CANVAS_PIXELS, MAX_EXPORT_CANVAS_SIDE, validateExportCanvasSize };
import { drawPageRegionsOnCanvas, preloadRegionFonts } from './textTypesetter';
import { DEFAULT_TYPESET_POLICY, type TypesetPolicy } from './typesetPolicy';
import type { ExportImageFormat, FontItem, PageItem, PdfTextRun, RegionItem } from './types';

/** 复用工作台唯一 Canvas 排版引擎将单页光栅化并同步捕获精确文本布局快照 */
export async function rasterizePageToBytes(
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  imageFormat: ExportImageFormat,
  includeText: boolean,
  opaqueWhiteBg: boolean,
  confirmRaw: () => Promise<boolean>,
  typesetPolicy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): Promise<{ bytes: Uint8Array; width: number; height: number; textRuns: PdfTextRun[] }> {
  const bitmap = await loadExportPageBitmap({
    cleanUrl: `${nmPageCleanUrl(page.id, page.updated_at)}&require_clean=1`,
    rawUrl: nmPageRawUrl(page.id),
    pageNumber: page.page_index + 1,
    confirmRaw,
  });

  try {
    if (includeText) {
      await preloadRegionFonts(regions, fonts, true, typesetPolicy);
    }

    validateExportCanvasSize(bitmap.width, bitmap.height, page.page_index + 1);
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('浏览器 2D Canvas 上下文初始化失败');
    if (opaqueWhiteBg) {
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
    }
    ctx.drawImage(bitmap, 0, 0);

    const textRuns: PdfTextRun[] = [];
    if (includeText) {
      drawPageRegionsOnCanvas(ctx, regions, bitmap.width, bitmap.height, fonts, textRuns, typesetPolicy);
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
    return { bytes, width: bitmap.width, height: bitmap.height, textRuns };
  } finally {
    bitmap.close();
  }
}
