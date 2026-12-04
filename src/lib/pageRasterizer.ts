import { nmPageCleanUrl } from './tauri';
import { drawPageRegionsOnCanvas, preloadRegionFonts } from './textTypesetter';
import type { ExportImageFormat, FontItem, PageItem, RegionItem } from './types';

/** 复用工作台唯一 Canvas 排版引擎将单页光栅化为目标格式二进制流，保证导出 100% 所见即所得 */
export async function rasterizePageToBytes(
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  imageFormat: ExportImageFormat,
  includeText: boolean,
): Promise<{ bytes: Uint8Array; width: number; height: number }> {
  const url = nmPageCleanUrl(page.id, page.updated_at);
  const resp = await fetch(url);
  if (!resp.ok) {
    throw new Error(`加载第 ${page.page_index + 1} 页底图失败 (${resp.status})`);
  }
  const blob = await resp.blob();
  const bitmap = await createImageBitmap(blob);

  try {
    if (includeText) {
      await preloadRegionFonts(regions, fonts, true);
    }

    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('浏览器 2D Canvas 上下文初始化失败');
    ctx.drawImage(bitmap, 0, 0);

    if (includeText) {
      drawPageRegionsOnCanvas(ctx, regions, bitmap.width, bitmap.height, fonts);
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
    return { bytes, width: bitmap.width, height: bitmap.height };
  } finally {
    bitmap.close();
  }
}
