interface ExportPageImage {
  cleanUrl: string;
  rawUrl: string;
  pageNumber: number;
  confirmRaw: () => Promise<boolean>;
}

/** 导出先请求底图。仅在协议返回底图不可用或 WebView 无法解码时询问原图回退。 */
export async function loadExportPageBitmap({
  cleanUrl, rawUrl, pageNumber, confirmRaw,
}: ExportPageImage): Promise<ImageBitmap> {
  const clean = await fetch(cleanUrl, { cache: 'no-store' });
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

  if (!await confirmRaw()) throw new Error('导出已取消');
  const raw = await fetch(rawUrl);
  if (!raw.ok) throw new Error(`加载第 ${pageNumber} 页原图失败 (${raw.status})`);
  return createImageBitmap(await raw.blob());
}
