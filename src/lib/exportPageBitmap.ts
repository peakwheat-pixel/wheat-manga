interface ExportPageImage {
  cleanUrl: string;
  rawUrl: string;
  pageNumber: number;
  confirmRaw: () => Promise<boolean>;
  signal?: AbortSignal;
}

export const MAX_EXPORT_CANVAS_SIDE = 32767;
export const MAX_EXPORT_CANVAS_PIXELS = 268_435_456;

/** 校验导出光栅化画布尺寸，防止长条漫超出浏览器 2D Canvas 上限被静默截断或编码失败 */
export function validateExportCanvasSize(width: number, height: number, pageNumber?: number): void {
  const prefix = pageNumber ? `第 ${pageNumber} 页` : '当前页面';
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
    throw new Error(`${prefix}图像尺寸非法 (${width}×${height})，无法导出`);
  }
  if (width > MAX_EXPORT_CANVAS_SIDE || height > MAX_EXPORT_CANVAS_SIDE) {
    throw new Error(`${prefix}尺寸 (${width}×${height}) 超出 2D 画布单边上限 (${MAX_EXPORT_CANVAS_SIDE}px)，请先拆分长页后再导出`);
  }
  if (width * height > MAX_EXPORT_CANVAS_PIXELS) {
    throw new Error(`${prefix}总像素 (${width}×${height}) 超出 2D 画布上限 (${MAX_EXPORT_CANVAS_PIXELS}px)，请先拆分长页后再导出`);
  }
}

/** 导出先请求底图。仅在协议返回底图不可用或 WebView 无法解码时询问原图回退。 */
export async function loadExportPageBitmap({
  cleanUrl, rawUrl, pageNumber, confirmRaw, signal,
}: ExportPageImage): Promise<ImageBitmap> {
  const clean = await fetch(cleanUrl, signal ? { cache: 'no-store', signal } : { cache: 'no-store' });
  if (clean.ok) {
    const blob = await clean.blob();
    try {
      return await createImageBitmap(blob);
    } catch {
      // 容器和尺寸检查通过后，编码数据仍可能损坏。
    }
  } else if (clean.status !== 409) {
    throw new Error(`加载第 ${pageNumber} 页底图失败 (${clean.status})`);
  }

  if (signal?.aborted) throw new Error('导出已取消');
  if (!await confirmRaw()) throw new Error('导出已取消');
  const raw = await fetch(rawUrl, signal ? { signal } : undefined);
  if (!raw.ok) throw new Error(`加载第 ${pageNumber} 页原图失败 (${raw.status})`);
  return createImageBitmap(await raw.blob());
}
