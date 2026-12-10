import { rasterizePageToBytes } from './pageRasterizer';
import { api } from './tauri';
import { parseTypesetPolicy, type TypesetPolicy } from './typesetPolicy';
import type { FontItem, PageItem, RegionItem } from './types';

/**
 * 单页快捷光栅化导出 PNG（前端复用工作台排版，仅二进制通道落盘）。
 * confirmRaw 由调用方提供带界面的确认：该页没有擦除底图时回退原图会带上原文，必须先征得同意。
 * 返回保存的文件名（取消返回 null）；完整路径只在 Rust 侧，前端拿到的是一次性令牌。
 */
export async function exportSinglePagePng(
  bookTitle: string,
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  typesetPolicy: TypesetPolicy | undefined,
  confirmRaw: () => Promise<boolean>,
): Promise<string | null> {
  const picked = await api.pickExportTarget({
    title: `导出第 ${page.page_index + 1} 页 PNG`,
    defaultFileName: `${bookTitle}_p${String(page.page_index + 1).padStart(3, '0')}.png`,
    filterName: 'PNG 图像',
    filterExts: ['png'],
  });
  if (!picked) return null;

  const policy = typesetPolicy ?? parseTypesetPolicy(await api.getSettingsMap().catch(() => null));
  const { bytes } = await rasterizePageToBytes(
    page,
    regions,
    fonts,
    'png',
    true,
    false,
    confirmRaw,
    policy,
  );
  await api.writeExportedFileBytes(picked.token, bytes);
  return picked.fileName;
}
