import { resolveEffectiveTextColor, resolveEffectiveWritingMode, resolveEffectiveTextAlign, resolveEffectiveBlockAlign } from './typesetBox.ts';
import { customFontCssFamily, findMatchingCustomFont, resolveRegionFontFamily } from './fontFamily.ts';
import type { FontItem, RegionItem } from './types.ts';

export type AlignMode = 'start' | 'center' | 'end';
export type WritingPref = 'auto' | 'vertical' | 'horizontal';

/** 全局排版默认值的值域，必须与后端 `settings_validation.rs` 的校验一致。
 *  前端按这里钳制、输入框的 min/max 也引用这里，避免两处各写一套导致越界值被静默改写。 */
export const TYPESET_DEFAULT_RANGES = {
  fontSize: { min: 8, max: 180, fallback: 26 },
  lineHeight: { min: 0.8, max: 3, fallback: 1.15 },
  strokeWidth: { min: 0, max: 12, fallback: 3 },
} as const;

export interface TypesetPolicy {
  autoFontEnabled: boolean;
  defaultFontFamily: string;
  narrationFontFamily: string;
  sfxFontFamily: string;
  autoFontSize: boolean;
  defaultFontSize: number;
  fontSizeOffset: number;
  boxPaddingPx: number;
  defaultWritingMode: WritingPref;
  defaultLineHeight: number;
  defaultTextAlign: AlignMode;
  defaultBlockAlign: AlignMode;
  autoTextColor: boolean;
  defaultTextColor: string;
  defaultStrokeEnabled: boolean;
  defaultStrokeColor: string;
  defaultStrokeWidth: number;
  autoBold: boolean;
}

export const DEFAULT_TYPESET_POLICY: TypesetPolicy = {
  autoFontEnabled: true,
  defaultFontFamily: '',
  narrationFontFamily: '',
  sfxFontFamily: '',
  autoFontSize: true,
  defaultFontSize: 26,
  fontSizeOffset: 0,
  boxPaddingPx: 0,
  defaultWritingMode: 'auto',
  defaultLineHeight: 1.15,
  defaultTextAlign: 'center',
  defaultBlockAlign: 'center',
  autoTextColor: true,
  defaultTextColor: '#000000',
  defaultStrokeEnabled: true,
  defaultStrokeColor: '#ffffff',
  defaultStrokeWidth: 3,
  autoBold: false,
};

function readBool(raw: unknown, fallback: boolean): boolean {
  return typeof raw === 'boolean' ? raw : fallback;
}

function readNum(raw: unknown, min: number, max: number, fallback: number): number {
  const n = typeof raw === 'number' ? raw : typeof raw === 'string' ? Number(raw) : Number.NaN;
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, n));
}

function readStr(raw: unknown, fallback = ''): string {
  return typeof raw === 'string' ? raw.trim() : fallback;
}

function readAlign(raw: unknown, fallback: AlignMode): AlignMode {
  return raw === 'start' || raw === 'center' || raw === 'end' ? raw : fallback;
}

function readWritingPref(raw: unknown, fallback: WritingPref): WritingPref {
  return raw === 'auto' || raw === 'vertical' || raw === 'horizontal' ? raw : fallback;
}

export function parseTypesetPolicy(settings?: Record<string, unknown> | null): TypesetPolicy {
  if (!settings) return { ...DEFAULT_TYPESET_POLICY };
  const strokeWidth = readNum(settings['typeset.default_stroke_width'], 0, 12, DEFAULT_TYPESET_POLICY.defaultStrokeWidth);
  return {
    autoFontEnabled: readBool(settings['typeset.auto_font_enabled'], DEFAULT_TYPESET_POLICY.autoFontEnabled),
    defaultFontFamily: readStr(settings['typeset.default_font_family']),
    narrationFontFamily: readStr(settings['typeset.narration_font_family']),
    sfxFontFamily: readStr(settings['typeset.sfx_font_family']),
    autoFontSize: readBool(settings['typeset.auto_font_size'], DEFAULT_TYPESET_POLICY.autoFontSize),
    defaultFontSize: readNum(settings['typeset.default_font_size'], 8, 180, DEFAULT_TYPESET_POLICY.defaultFontSize),
    fontSizeOffset: readNum(settings['typeset.font_size_offset'], -20, 20, DEFAULT_TYPESET_POLICY.fontSizeOffset),
    boxPaddingPx: readNum(settings['typeset.box_padding_px'], -40, 80, DEFAULT_TYPESET_POLICY.boxPaddingPx),
    defaultWritingMode: readWritingPref(settings['typeset.default_writing_mode'], DEFAULT_TYPESET_POLICY.defaultWritingMode),
    defaultLineHeight: readNum(settings['typeset.default_line_height'], 0.8, 3.0, DEFAULT_TYPESET_POLICY.defaultLineHeight),
    defaultTextAlign: readAlign(settings['typeset.default_text_align'], DEFAULT_TYPESET_POLICY.defaultTextAlign),
    defaultBlockAlign: readAlign(settings['typeset.default_block_align'], DEFAULT_TYPESET_POLICY.defaultBlockAlign),
    autoTextColor: readBool(settings['typeset.auto_text_color'], DEFAULT_TYPESET_POLICY.autoTextColor),
    defaultTextColor: readStr(settings['typeset.default_text_color'], DEFAULT_TYPESET_POLICY.defaultTextColor) || '#000000',
    defaultStrokeEnabled: readBool(settings['typeset.default_stroke_enabled'], DEFAULT_TYPESET_POLICY.defaultStrokeEnabled),
    defaultStrokeColor: readStr(settings['typeset.default_stroke_color'], DEFAULT_TYPESET_POLICY.defaultStrokeColor) || '#ffffff',
    defaultStrokeWidth: strokeWidth,
    autoBold: readBool(settings['typeset.auto_bold'], DEFAULT_TYPESET_POLICY.autoBold),
  };
}

function matchKeywords(font: FontItem, patterns: RegExp[]): boolean {
  const hay = `${font.name} ${font.filename}`.toLowerCase();
  return patterns.some((re) => re.test(hay));
}

/** 按场景（拟声词 / 旁白气泡外 / 对白）从外置 fonts/ 中自动择优一款字体 */
export function pickAutoCustomFont(
  region: Pick<RegionItem, 'in_bubble' | 'is_sfx'>,
  fonts: FontItem[],
): FontItem | undefined {
  const customs = fonts.filter((f) => f.source === 'custom');
  if (customs.length === 0) return undefined;

  const dialogueBest =
    customs.find((f) => matchKeywords(f, [/sourcehan\s*sans|notosans|noto\s*sans|黑|圆|漫/i])) ??
    customs.find((f) => matchKeywords(f, [/bold|heavy/i]) && !matchKeywords(f, [/serif|song|kai|明|宋|楷|抖/i])) ??
    customs[0];

  if (region.is_sfx) {
    return (
      customs.find((f) => matchKeywords(f, [/sfx|抖|手|狂|艺|pop|comic/i])) ??
      customs.find((f) => matchKeywords(f, [/粗|heavy|bold/i])) ??
      dialogueBest
    );
  }
  if (!region.in_bubble) {
    return customs.find((f) => matchKeywords(f, [/serif|song|kai|明|宋|楷/i])) ?? dialogueBest;
  }
  return dialogueBest;
}

function resolveConfiguredFamily(
  region: Pick<RegionItem, 'font_family' | 'in_bubble' | 'is_sfx'>,
  fonts: FontItem[],
  policy: TypesetPolicy,
): string | null {
  const explicit = region.font_family?.trim();
  if (explicit) return explicit;
  if (region.is_sfx && policy.sfxFontFamily) return policy.sfxFontFamily;
  if (!region.in_bubble && !region.is_sfx && policy.narrationFontFamily) return policy.narrationFontFamily;
  if (policy.defaultFontFamily) return policy.defaultFontFamily;
  if (policy.autoFontEnabled) {
    const picked = pickAutoCustomFont(region, fonts);
    if (picked) return customFontCssFamily(picked);
  }
  return null;
}

export function resolveEffectiveCustomFont(
  region: Pick<RegionItem, 'font_family' | 'in_bubble' | 'is_sfx'>,
  fonts: FontItem[],
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): FontItem | undefined {
  const target = resolveConfiguredFamily(region, fonts, policy);
  return target ? findMatchingCustomFont(target, fonts) : undefined;
}

export function resolveEffectiveFontFamily(
  region: Pick<RegionItem, 'font_family' | 'in_bubble' | 'is_sfx'>,
  fonts: FontItem[],
  policy: TypesetPolicy = DEFAULT_TYPESET_POLICY,
): string {
  const target = resolveConfiguredFamily(region, fonts, policy);
  if (target) return resolveRegionFontFamily(target, fonts);
  return '"Source Han Sans SC", "Noto Sans SC", "Microsoft YaHei", "SimHei", "PingFang SC", sans-serif';
}

function hexLuma(hex: string): number {
  const clean = hex.trim().replace(/^#/, '');
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) return 0;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return 0.299 * r + 0.587 * g + 0.114 * b;
}

export function resolveEffectiveStroke(
  region: Pick<RegionItem, 'stroke_width' | 'stroke_color' | 'text_color' | 'manual_edited'>,
  policy: TypesetPolicy,
  pageW: number,
  pageH: number,
): { color: string | null; width: number } {
  if (region.stroke_width > 0 || region.manual_edited) {
    const w = region.stroke_width > 0 ? region.stroke_width : 0;
    const c = w > 0 ? (region.stroke_color || '#ffffff') : null;
    return { color: c, width: w };
  }
  if (!policy.defaultStrokeEnabled || policy.defaultStrokeWidth <= 0) {
    return { color: null, width: 0 };
  }
  const scale = Math.max(0.85, Math.min(2.0, Math.min(pageW, pageH) / 1200));
  const width = Math.min(8, Math.max(1.2, Number((policy.defaultStrokeWidth * scale).toFixed(2))));
  const baseColor = policy.defaultStrokeColor || '#ffffff';
  const textLuma = hexLuma(resolveEffectiveTextColor(region, policy));
  const strokeLuma = hexLuma(baseColor);
  const color = textLuma > 195 && strokeLuma > 180 ? '#000000' : baseColor;
  return { color, width };
}

type FontRegion = Pick<RegionItem, 'font_size' | 'manual_edited' | 'region_locked' | 'translation_locked'>;

/** null 表示自动适配。保留已精修或锁定区域自身的字号选择（包括自动）。 */
export function effectiveFontSize(region: FontRegion, policy: TypesetPolicy): number | null {
  if (region.manual_edited || region.region_locked || region.translation_locked) return region.font_size;
  return policy.autoFontSize ? null : policy.defaultFontSize;
}

export function shouldAutoFitFontSize(region: FontRegion, policy: TypesetPolicy): boolean {
  return effectiveFontSize(region, policy) == null;
}

/** 计算旧书未精修气泡进入精修面板时的等效草稿样式，确保首次编辑不发生字号骤缩或白边消失 */
export function resolveEffectiveRegionDraftDefaults(
  region: Pick<
    RegionItem,
    'font_size' | 'stroke_width' | 'stroke_color' | 'text_color' | 'line_height' | 'manual_edited' | 'region_locked' | 'translation_locked'
  >,
  policy: TypesetPolicy,
): { fontSize: number | null; strokeWidth: number; strokeColor: string; lineHeight: number } {
  if (region.manual_edited) {
    return {
      fontSize: region.font_size,
      strokeWidth: region.stroke_width,
      strokeColor: region.stroke_color || '#ffffff',
      lineHeight: region.line_height || 1.25,
    };
  }
  const fontSize = effectiveFontSize(region, policy);
  const strokeWidth =
    region.stroke_width === 0 && policy.defaultStrokeEnabled && policy.defaultStrokeWidth > 0
      ? policy.defaultStrokeWidth
      : region.stroke_width;
  const baseStrokeColor = (region.stroke_width > 0 && region.stroke_color) || policy.defaultStrokeColor || '#ffffff';
  const strokeColor =
    strokeWidth > 0 && region.stroke_width === 0 && hexLuma(resolveEffectiveTextColor(region, policy)) > 195 && hexLuma(baseStrokeColor) > 180
      ? '#000000'
      : baseStrokeColor;
  const lineHeight =
    Math.abs((region.line_height || 1.25) - 1.25) < 1e-3
      ? policy.defaultLineHeight
      : (region.line_height || policy.defaultLineHeight || 1.15);
  return { fontSize, strokeWidth, strokeColor, lineHeight };
}

export {
  resolveEffectiveBlockAlign,
  resolveEffectiveBoxPx,
  resolveEffectiveTextAlign,
  resolveEffectiveTextColor,
  resolveEffectiveWritingMode,
} from './typesetBox.ts';

// 首次编辑会将 manual_edited 置真。先把当前可见样式作为该次编辑的基线。
export function firstEditStyle(region: RegionItem, policy: TypesetPolicy): Partial<RegionItem> {
  if (region.manual_edited) return {};
  const draft = resolveEffectiveRegionDraftDefaults(region, policy);
  let style = region.style_json;
  try {
    const data = JSON.parse(style || '{}');
    if (data && typeof data === 'object' && !Array.isArray(data)) {
      style = JSON.stringify({ ...data, block_align: resolveEffectiveBlockAlign(region, policy) });
    }
  } catch { /* 不覆盖无法解析的旧元数据 */ }
  return {
    font_size: draft.fontSize, line_height: draft.lineHeight,
    stroke_color: draft.strokeColor, stroke_width: draft.strokeWidth,
    text_color: resolveEffectiveTextColor(region, policy),
    writing_mode: resolveEffectiveWritingMode(region, policy),
    text_align: resolveEffectiveTextAlign(region, policy),
    style_json: style,
  };
}
