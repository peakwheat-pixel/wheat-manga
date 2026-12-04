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

function fnv1aHashHex(input: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, '0');
}

function legacyCustomFontCssFamily(font: Pick<FontItem, 'filename' | 'name'>): string {
  const safe = (font.filename || font.name).replace(/[^a-zA-Z0-9_-]/g, '_');
  return `nm-custom-${safe}`;
}

/** 生成稳定的外置字体 CSS family（追加文件名 FNV-1a 哈希，彻底防止中文名字体塌缩冲突） */
export function customFontCssFamily(font: Pick<FontItem, 'filename' | 'name'>): string {
  const key = font.filename || font.name;
  const safePrefix = key.replace(/[^a-zA-Z0-9_-]/g, '_').slice(0, 24);
  return `nm-custom-${safePrefix}-${fnv1aHashHex(key)}`;
}

export function systemFontCssFamily(font: Pick<FontItem, 'name'>): string {
  const key = font.name.trim().toLowerCase();
  return WINDOWS_FONT_FILE_TO_FAMILY[key] ?? font.name;
}

export function findMatchingCustomFont(target: string | null | undefined, fonts: FontItem[]): FontItem | undefined {
  const raw = target?.trim();
  if (!raw) return undefined;
  return (
    fonts.find(
      (f) =>
        f.source === 'custom' &&
        (customFontCssFamily(f) === raw || f.filename === raw || f.name === raw),
    ) ??
    fonts.find((f) => f.source === 'custom' && legacyCustomFontCssFamily(f) === raw)
  );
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
  const matchedCustom = findMatchingCustomFont(raw, fonts);
  if (matchedCustom) {
    return `"${customFontCssFamily(matchedCustom)}", ${fallback}`;
  }
  const safe = raw.replace(/"/g, '');
  return `"${safe}", ${fallback}`;
}
