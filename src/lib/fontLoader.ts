import { nmCustomFontUrl } from './tauri';
import type { FontItem } from './types';

export const BUILTIN_SYSTEM_FAMILIES: readonly string[] = [
  'Microsoft YaHei',
  'SimHei',
  'SimSun',
  'KaiTi',
  'FangSong',
  'Noto Sans SC',
  'Source Han Sans SC',
];

const WINDOWS_FONT_FILE_TO_FAMILY: Record<string, string> = {
  msyh: 'Microsoft YaHei',
  msyhbd: 'Microsoft YaHei',
  msyhl: 'Microsoft YaHei Light',
  simhei: 'SimHei',
  simsun: 'SimSun',
  simkai: 'KaiTi',
  simfang: 'FangSong',
  stsong: 'STSong',
  stkaiti: 'STKaiti',
  stxihei: 'STXihei',
  deng: 'DengXian',
  dengb: 'DengXian',
  meiryo: 'Meiryo',
  msgothic: 'MS Gothic',
  yugothic: 'Yu Gothic',
  malgun: 'Malgun Gothic',
};

const loadedFonts = new Map<string, Promise<string>>();

export function customFontCssFamily(font: Pick<FontItem, 'filename' | 'name'>): string {
  const safe = (font.filename || font.name).replace(/[^a-zA-Z0-9_-]/g, '_');
  return `nm-custom-${safe}`;
}

export function systemFontCssFamily(font: Pick<FontItem, 'name'>): string {
  const key = font.name.trim().toLowerCase();
  return WINDOWS_FONT_FILE_TO_FAMILY[key] ?? font.name;
}

/** 通过 nm://localhost/font/{filename} 按需注册外置 .ttf/.otf 字体到 document.fonts */
export function ensureCustomFontLoaded(font: FontItem): Promise<string> {
  if (font.source !== 'custom') {
    return Promise.resolve(systemFontCssFamily(font));
  }
  const family = customFontCssFamily(font);
  const existing = loadedFonts.get(font.filename);
  if (existing) return existing;

  const task = (async () => {
    if (typeof FontFace === 'undefined' || typeof document === 'undefined') {
      return family;
    }
    const face = new FontFace(family, `url("${nmCustomFontUrl(font.filename)}")`);
    const loaded = await face.load();
    document.fonts.add(loaded);
    return family;
  })().catch((err) => {
    loadedFonts.delete(font.filename);
    throw err;
  });

  loadedFonts.set(font.filename, task);
  return task;
}

/** 解析气泡最终 CSS font-family 栈，缺省安全回退到常用无衬线中文字体 */
export function resolveRegionFontFamily(fontFamily: string | null, fonts: FontItem[]): string {
  const fallback = '"Microsoft YaHei", "PingFang SC", "Noto Sans CJK SC", sans-serif';
  const raw = fontFamily?.trim();
  if (!raw) return fallback;
  const matchedCustom = fonts.find(
    (f) =>
      f.source === 'custom' &&
      (customFontCssFamily(f) === raw || f.filename === raw || f.name === raw),
  );
  if (matchedCustom) {
    return `"${customFontCssFamily(matchedCustom)}", ${fallback}`;
  }
  const safe = raw.replace(/"/g, '');
  return `"${safe}", ${fallback}`;
}
