import { drawPageRegionsOnCanvas, drawRegionTextOnCanvas } from './canvasTypesetDraw';
import { ensureCustomFontLoaded } from './fontLoader';
import {
  DEFAULT_TYPESET_POLICY,
  resolveEffectiveCustomFont,
  type TypesetPolicy,
} from './typesetPolicy';
import type { FontItem, RegionItem } from './types';

export { drawPageRegionsOnCanvas, drawRegionTextOnCanvas };

/** 收集一组气泡依赖的所有自定义外置字体（strict=true 时若引用了缺失外置字体立即抛错） */
export function collectRequiredCustomFonts(
  regions: RegionItem[],
  fonts: FontItem[],
  strict = false,
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): FontItem[] {
  const targets = new Map<string, FontItem>();
  for (const r of regions) {
    const custom = resolveEffectiveCustomFont(r, fonts, policy);
    if (custom) {
      targets.set(custom.filename, custom);
    } else if (strict && r.font_family?.trim().startsWith('nm-custom-')) {
      throw new Error(`找不到引用的外置字体 "${r.font_family}"，请检查 fonts/ 目录后再导出`);
    }
  }
  return Array.from(targets.values());
}

/** 预加载页面气泡依赖的自定义外置字体（含全局自动字体择优命中项）；strict=true 时缺失外置字体直接抛错 */
export async function preloadRegionFonts(
  regions: RegionItem[],
  fonts: FontItem[],
  strict = false,
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): Promise<void> {
  const targets = collectRequiredCustomFonts(regions, fonts, strict, policy);
  await Promise.all(
    targets.map(async (f) => {
      try {
        await ensureCustomFontLoaded(f);
      } catch (err) {
        if (strict) {
          throw new Error(`加载外置字体 "${f.name}" (${f.filename}) 失败: ${String(err)}`);
        }
      }
    }),
  );
  if (typeof document !== 'undefined' && document.fonts) {
    await document.fonts.ready;
  }
}
