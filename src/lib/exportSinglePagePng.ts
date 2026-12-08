import { save } from '@tauri-apps/plugin-dialog';
import { rasterizePageToBytes } from './pageRasterizer';
import { api } from './tauri';
import { parseTypesetPolicy, type TypesetPolicy } from './typesetPolicy';
import type { FontItem, PageItem, RegionItem } from './types';

/** 单页快捷光栅化导出 PNG（前端复用工作台排版，仅二进制通道落盘） */
export async function exportSinglePagePng(
  bookTitle: string,
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  typesetPolicy?: TypesetPolicy,
): Promise<string | null> {
  const defaultName = `${bookTitle}_p${String(page.page_index + 1).padStart(3, '0')}.png`;
  const picked = await save({
    title: `导出第 ${page.page_index + 1} 页 PNG`,
    defaultPath: defaultName,
    filters: [{ name: 'PNG 图像', extensions: ['png'] }],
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
    async () => true,
    policy,
  );
  await api.writeExportedFileBytes(picked, bytes);
  return picked;
}
