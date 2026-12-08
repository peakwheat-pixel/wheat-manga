import {
  BUILTIN_SYSTEM_FAMILIES,
  customFontCssFamily,
  findMatchingCustomFont,
  resolveRegionFontFamily,
  systemFontCssFamily,
} from './fontFamily';
import { nmCustomFontUrl } from './tauri';
import type { FontItem } from './types';

export {
  BUILTIN_SYSTEM_FAMILIES,
  customFontCssFamily,
  findMatchingCustomFont,
  resolveRegionFontFamily,
  systemFontCssFamily,
};

const loadedFonts = new Map<string, Promise<string>>();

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
