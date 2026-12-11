import type { FontItem } from './types.ts';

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

/**
 * 旧版本（提交 `6c4ff0a` 之前）保存的 `font_family` 是系统字体的**文件名 stem**
 * （如 `SourceHanSansSC-Bold`、`msyh`），现在存的是 name 表里的族名。
 * 这里只做旧值兼容：按 `filename` 的 stem 找回对应的字体，返回它现在应存的族名；
 * 找不到对应字体时原样返回，新值的解析完全不受影响（N14）
 */
export function resolveLegacySystemFontFamily(saved: string, fonts: FontItem[]): string {
  const raw = saved.trim();
  if (!raw) return saved;
  const key = raw.toLowerCase();
  const byStem = fonts.find((f) => {
    if (f.source !== 'system') return false;
    const stem = f.filename.replace(/\.[^.]+$/, '');
    return stem.toLowerCase() === key;
  });
  if (byStem) return systemFontCssFamily(byStem);
  // 旧值也可能是内置映射表里的小写文件名（如 `msyh` → Microsoft YaHei）
  return WINDOWS_FONT_FILE_TO_FAMILY[key] ?? saved;
}


/** 字体在列表里的显示名：带子族名（字重），同一族名的多个字重才分得开；后端没给显示名时退回族名 */
export function fontDisplayName(font: Pick<FontItem, 'name'> & Partial<Pick<FontItem, 'display_name'>>): string {
  return font.display_name?.trim() || font.name;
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

/** 解析气泡最终 CSS font-family 栈，缺省安全回退到常用无衬线中文字体 */
export function resolveRegionFontFamily(fontFamily: string | null, fonts: FontItem[]): string {
  const fallback = '"Microsoft YaHei", "PingFang SC", "Noto Sans CJK SC", sans-serif';
  const raw = fontFamily?.trim();
  if (!raw) return fallback;
  const matchedCustom = findMatchingCustomFont(raw, fonts);
  if (matchedCustom) {
    return `"${customFontCssFamily(matchedCustom)}", ${fallback}`;
  }
  // 旧版本存的系统字体文件名 stem：换成当前应存的族名，否则会落到默认字体（N14）
  const safe = resolveLegacySystemFontFamily(raw, fonts).replace(/"/g, '');
  return `"${safe}", ${fallback}`;
}
