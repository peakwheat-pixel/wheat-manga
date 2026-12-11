import type { StyleDraft } from '@/components/workbench/RegionStyleFields';
import type { RegionItem } from '@/lib/types';

interface NumberRange {
  min: number;
  max: number;
  /** 空白或不是数字时用的值 */
  fallback: number;
}

/** 与后端 `sanitize_style_nums`（src-tauri/src/db/repo_workbench.rs）相同的值域。
 *  实时预览按同一口径钳制，预览、输入框与最后存进去的才是同一个值 */
export const STYLE_NUMBER_RANGES: Record<'fontSize' | 'lineHeight' | 'letterSpacing' | 'rotation' | 'strokeWidth', NumberRange> = {
  fontSize: { min: 6, max: 240, fallback: 6 },
  lineHeight: { min: 0.8, max: 3, fallback: 1.25 },
  letterSpacing: { min: -0.2, max: 1, fallback: 0 },
  rotation: { min: -180, max: 180, fallback: 0 },
  strokeWidth: { min: 0, max: 12, fallback: 0 },
};

/** 输入框里的文本解析成数值；空白或不是数字返回 null */
export function parseNumberInput(raw: string): number | null {
  const text = raw.trim();
  if (!text) return null;
  const value = Number(text);
  return Number.isFinite(value) ? value : null;
}

export function clampNumber(value: number | null, range: NumberRange): number {
  if (value === null) return range.fallback;
  return Math.min(range.max, Math.max(range.min, value));
}

/** 步进输入框失焦 / 回车时的提交值：越界钳制；清空或不是数字返回 null，表示保持原值 */
export function resolveStepperInput(raw: string, min: number, max: number, integer = true): number | null {
  const parsed = parseNumberInput(raw);
  if (parsed === null) return null;
  return Math.min(max, Math.max(min, integer ? Math.round(parsed) : parsed));
}

/**
 * 设置项输入框失焦时的提交值（N23）。清空或不是数字返回 `null`，表示「保持原值」：
 * 与 `resolveStepperInput` 同一口径，不再把空串当成 0 再钳到下限写进设置
 */
export function resolveSettingNumber(raw: string, min: number, max: number): number | null {
  const parsed = parseNumberInput(raw);
  if (parsed === null) return null;
  return Math.min(max, Math.max(min, parsed));
}

export interface StyleNumbers {
  fontSize: number | null;
  lineHeight: number;
  letterSpacing: number;
  rotation: number;
  strokeWidth: number;
}

/** 样式草稿里五个数值字段落库时实际生效的值 */
export function resolveStyleNumbers(draft: StyleDraft): StyleNumbers {
  const fontSize = parseNumberInput(draft.fs);
  return {
    fontSize: fontSize === null ? null : clampNumber(fontSize, STYLE_NUMBER_RANGES.fontSize),
    lineHeight: clampNumber(parseNumberInput(draft.lh), STYLE_NUMBER_RANGES.lineHeight),
    letterSpacing: clampNumber(parseNumberInput(draft.ls), STYLE_NUMBER_RANGES.letterSpacing),
    rotation: clampNumber(parseNumberInput(draft.rot), STYLE_NUMBER_RANGES.rotation),
    strokeWidth: clampNumber(parseNumberInput(draft.sw), STYLE_NUMBER_RANGES.strokeWidth),
  };
}

/** 提交后把输入框文本回写成钳制后的值（如 `-5` → `0.8`）；留空的字段保持留空 */
export function clampStyleDraft(draft: StyleDraft): StyleDraft {
  const rewrite = (raw: string, range: NumberRange) => {
    const parsed = parseNumberInput(raw);
    return parsed === null ? raw : String(clampNumber(parsed, range));
  };
  return {
    ...draft,
    fs: rewrite(draft.fs, STYLE_NUMBER_RANGES.fontSize),
    lh: rewrite(draft.lh, STYLE_NUMBER_RANGES.lineHeight),
    ls: rewrite(draft.ls, STYLE_NUMBER_RANGES.letterSpacing),
    rot: rewrite(draft.rot, STYLE_NUMBER_RANGES.rotation),
    sw: rewrite(draft.sw, STYLE_NUMBER_RANGES.strokeWidth),
  };
}

/** 实时预览与待保存共用的那份气泡：数值已按后端值域钳制 */
export function buildPreviewRegion(base: RegionItem, tr: string, src: string, st: StyleDraft): RegionItem {
  const num = resolveStyleNumbers(st);
  return {
    ...base,
    translated_text: tr,
    source_text: src,
    font_size: num.fontSize,
    line_height: num.lineHeight,
    letter_spacing: num.letterSpacing,
    rotation: num.rotation,
    text_color: st.tc || '#000000',
    stroke_color: num.strokeWidth > 0 ? st.sc : base.stroke_color,
    stroke_width: num.strokeWidth,
    bg_color: st.bg && st.bg.trim() ? st.bg : null,
    manual_edited: true,
  };
}
