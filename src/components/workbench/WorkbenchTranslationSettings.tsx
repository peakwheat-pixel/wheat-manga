import { useEffect, useState } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { Input, Select } from '@/components/ui/Input';
import { FontPicker } from '@/components/workbench/FontPicker';
import { TypesetApplyFooter } from '@/components/workbench/TypesetApplyFooter';
import { WorkbenchTranslationAdvanced } from '@/components/workbench/WorkbenchTranslationAdvanced';
import { resolveSettingNumber } from '@/components/workbench/numericInput';
import type { BookSummary, FontItem, LanguageHint, SfxPolicy } from '@/lib/types';
import { TYPESET_DEFAULT_RANGES, type AlignMode, type TypesetPolicy, type WritingPref } from '@/lib/typesetPolicy';

interface WorkbenchTranslationSettingsProps {
  activeBook: BookSummary | null;
  hasActivePage: boolean;
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  settingsMap: Record<string, unknown>;
  disabled: boolean;
  onUpdateSetting: (key: string, value: unknown) => void;
  onChangeFontSizeOffset: (val: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (val: number) => void;
  onResetBoxPaddingPx: () => void;
  onApplyToAll: (scope: 'page' | 'book', overrideManual: boolean) => void;
  onUpdateBookOptions?: (languageHint: LanguageHint, sfxPolicy: SfxPolicy) => void;
  /** 透传给字体选择器：外置字体加载失败时提示 */
  onNotify?: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchTranslationSettings(props: WorkbenchTranslationSettingsProps) {
  const {
    activeBook, hasActivePage, fonts, typesetPolicy, settingsMap, disabled,
    onUpdateSetting, onChangeFontSizeOffset, onResetFontSizeOffset,
    onChangeBoxPaddingPx, onResetBoxPaddingPx, onApplyToAll, onUpdateBookOptions, onNotify,
  } = props;

  const [textCardOpen, setTextCardOpen] = useState(true);

  const [fsDraft, setFsDraft] = useState(String(typesetPolicy.defaultFontSize));
  const [lhDraft, setLhDraft] = useState(String(typesetPolicy.defaultLineHeight));
  const [swDraft, setSwDraft] = useState(String(typesetPolicy.defaultStrokeWidth));

  useEffect(() => setFsDraft(String(typesetPolicy.defaultFontSize)), [typesetPolicy.defaultFontSize]);
  useEffect(() => setLhDraft(String(typesetPolicy.defaultLineHeight)), [typesetPolicy.defaultLineHeight]);
  useEffect(() => setSwDraft(String(typesetPolicy.defaultStrokeWidth)), [typesetPolicy.defaultStrokeWidth]);

  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');

  const commitNum = (raw: string, range: { min: number; max: number; fallback: number }, key: string, setDraft: (s: string) => void) => {
    // 清空或不是数字：保持原值，不把空串当 0 再钳到下限写进设置（N23）
    const val = resolveSettingNumber(raw, range.min, range.max);
    if (val === null) {
      setDraft(String(settingsMap[key] ?? range.fallback));
      return;
    }
    setDraft(String(val));
    onUpdateSetting(key, val);
  };

  return (
    <div className="space-y-2.5 overflow-y-auto p-3 text-xs">
      <div className="border-b border-[var(--border)] pb-1.5 text-center text-sm font-bold text-[var(--ink)]">
        翻译设置
      </div>

      {/* 主设置卡片：文字设置（对齐图 3 结构） */}
      <div className="rounded-xl border border-[var(--border)] bg-[var(--surface)] shadow-xs">
        <button
          type="button"
          onClick={() => setTextCardOpen((v) => !v)}
          className="flex w-full items-center justify-between px-3 py-2 text-left text-xs font-bold text-[var(--ink)] hover:bg-[var(--surface-muted)] cursor-pointer"
        >
          <span>文字设置</span>
          {textCardOpen ? <ChevronDown className="h-3.5 w-3.5 text-[var(--ink-muted)]" /> : <ChevronRight className="h-3.5 w-3.5 text-[var(--ink-muted)]" />}
        </button>

        {textCardOpen && (
          <div className="space-y-2.5 border-t border-[var(--border)] p-3">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-[var(--ink)]">字体排版</span>
              <span className="text-[11px] text-[var(--ink-muted)]">实时预览并作用于新翻译</span>
            </div>

            <div className="space-y-1.5">
              <span className="block text-[var(--ink-secondary)]">字号</span>
              <Input
                type="number"
                min={TYPESET_DEFAULT_RANGES.fontSize.min}
                max={TYPESET_DEFAULT_RANGES.fontSize.max}
                disabled={typesetPolicy.autoFontSize}
                value={fsDraft}
                onChange={(e) => setFsDraft(e.target.value)}
                onBlur={() => commitNum(fsDraft, TYPESET_DEFAULT_RANGES.fontSize, 'typeset.default_font_size', setFsDraft)}
                className="h-8 text-center text-xs"
              />
              <label className="inline-flex items-center gap-1.5 rounded bg-[var(--surface-muted)] px-2 py-1 text-[11px] font-medium text-[var(--accent)] cursor-pointer">
                <input
                  type="checkbox"
                  checked={typesetPolicy.autoFontSize}
                  onChange={(e) => onUpdateSetting('typeset.auto_font_size', e.target.checked)}
                />
                自动计算初始字号
              </label>
            </div>

            <div className="space-y-1">
              <span className="block text-[var(--ink-secondary)]">文本字体</span>
              <FontPicker
                value={typesetPolicy.defaultFontFamily || null}
                fonts={fonts}
                alignRight
                emptyLabel="自动择优（外置 fonts/ → 思源黑体）"
                onChange={(val) => onUpdateSetting('typeset.default_font_family', val ?? '')}
                onNotify={onNotify}
              />
            </div>

            <label className="block space-y-1">
              <span className="block text-[var(--ink-secondary)]">排版方向</span>
              <Select
                className="h-8 text-xs"
                value={typesetPolicy.defaultWritingMode}
                onChange={(e) => onUpdateSetting('typeset.default_writing_mode', e.target.value as WritingPref)}
              >
                <option value="auto">自动（根据检测）</option>
                <option value="vertical">竖排（从右到左）</option>
                <option value="horizontal">横排（从左到右）</option>
              </Select>
            </label>

            <label className="block space-y-1">
              <span className="block text-[var(--ink-secondary)]">行间距</span>
              <Input
                type="number"
                step={0.05}
                min={TYPESET_DEFAULT_RANGES.lineHeight.min}
                max={TYPESET_DEFAULT_RANGES.lineHeight.max}
                value={lhDraft}
                onChange={(e) => setLhDraft(e.target.value)}
                onBlur={() => commitNum(lhDraft, TYPESET_DEFAULT_RANGES.lineHeight, 'typeset.default_line_height', setLhDraft)}
                className="h-8 text-center text-xs"
              />
            </label>

            <label className="block space-y-1">
              <span className="block text-[var(--ink-secondary)]">行内对齐</span>
              <Select
                className="h-8 text-xs"
                value={typesetPolicy.defaultTextAlign}
                onChange={(e) => onUpdateSetting('typeset.default_text_align', e.target.value as AlignMode)}
              >
                <option value="start">起始（左 / 顶）</option>
                <option value="center">居中</option>
                <option value="end">末尾（右 / 底）</option>
              </Select>
            </label>

            <label className="block space-y-1">
              <span className="block text-[var(--ink-secondary)]">文本块对齐</span>
              <Select
                className="h-8 text-xs"
                value={typesetPolicy.defaultBlockAlign}
                onChange={(e) => onUpdateSetting('typeset.default_block_align', e.target.value as AlignMode)}
              >
                <option value="start">起始（顶 / 右）</option>
                <option value="center">居中</option>
                <option value="end">末尾（底 / 左）</option>
              </Select>
            </label>

            {/* 颜色与填充 */}
            <div className="space-y-2.5 border-t-2 border-emerald-500 pt-2.5">
              <span className="block font-semibold text-[var(--ink)]">颜色与填充</span>

              <div className="space-y-1">
                <span className="block text-[var(--ink-secondary)]">文字颜色</span>
                <div className="flex items-center gap-2">
                  <input
                    type="color"
                    value={typesetPolicy.defaultTextColor}
                    onChange={(e) => onUpdateSetting('typeset.default_text_color', e.target.value)}
                    className="h-8 flex-1 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
                  />
                  <label className="inline-flex h-8 items-center gap-1.5 rounded border border-[var(--border)] bg-[var(--bg)] px-2.5 text-[var(--ink-secondary)] cursor-pointer">
                    <input
                      type="checkbox"
                      checked={typesetPolicy.autoTextColor}
                      onChange={(e) => onUpdateSetting('typeset.auto_text_color', e.target.checked)}
                    />
                    自动
                  </label>
                </div>
                <p className="text-[10px] text-[var(--ink-muted)]">
                  {typesetPolicy.autoTextColor ? '自动：黑/灰字用此默认色配描边，仅彩色与反白字取原色。' : '已固定使用此颜色（未手动精修气泡）。'}
                </p>
              </div>

              <label className="block space-y-1">
                <span className="block text-[var(--ink-secondary)]">气泡填充方式</span>
                <Select
                  className="h-8 text-xs"
                  value={inpaintStrategy}
                  onChange={(e) => onUpdateSetting('inpaint.strategy', e.target.value)}
                >
                  <option value="lama">lama漫画 (推荐)</option>
                  <option value="auto">自动快填（低方差气泡内）</option>
                  <option value="solid_fill">纯色快填</option>
                </Select>
              </label>
            </div>

            {/* 描边 */}
            <div className="space-y-2 border-t-2 border-amber-400 pt-2.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-[var(--ink)]">描边</span>
                <label className="inline-flex items-center gap-1.5 rounded bg-[var(--surface-muted)] px-2 py-0.5 text-[11px] font-medium text-[var(--accent)] cursor-pointer">
                  <input
                    type="checkbox"
                    checked={typesetPolicy.defaultStrokeEnabled}
                    onChange={(e) => onUpdateSetting('typeset.default_stroke_enabled', e.target.checked)}
                  />
                  启用描边
                </label>
              </div>

              <div className="grid grid-cols-2 gap-2">
                <label className="space-y-1">
                  <span className="block text-[var(--ink-secondary)]">描边颜色</span>
                  <input
                    type="color"
                    disabled={!typesetPolicy.defaultStrokeEnabled}
                    value={typesetPolicy.defaultStrokeColor}
                    onChange={(e) => onUpdateSetting('typeset.default_stroke_color', e.target.value)}
                    className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5 disabled:opacity-45"
                  />
                </label>
                <div className="space-y-1">
                  <span className="block text-[var(--ink-secondary)]">描边宽度 (px)</span>
                  <Input
                    type="number"
                    step={0.5}
                    min={TYPESET_DEFAULT_RANGES.strokeWidth.min}
                    max={TYPESET_DEFAULT_RANGES.strokeWidth.max}
                    disabled={!typesetPolicy.defaultStrokeEnabled}
                    value={swDraft}
                    onChange={(e) => setSwDraft(e.target.value)}
                    onBlur={() => commitNum(swDraft, TYPESET_DEFAULT_RANGES.strokeWidth, 'typeset.default_stroke_width', setSwDraft)}
                    className="h-8 text-center text-xs"
                  />
                  <p className="text-[10px] text-[var(--ink-muted)]">0 表示无描边。</p>
                </div>
              </div>
            </div>

            <TypesetApplyFooter bookId={activeBook?.id ?? null} hasActivePage={hasActivePage} disabled={disabled} onApplyToAll={onApplyToAll} />
          </div>
        )}
      </div>

      <WorkbenchTranslationAdvanced
        activeBook={activeBook}
        fonts={fonts}
        typesetPolicy={typesetPolicy}
        settingsMap={settingsMap}
        disabled={disabled}
        onUpdateSetting={onUpdateSetting}
        onChangeFontSizeOffset={onChangeFontSizeOffset}
        onResetFontSizeOffset={onResetFontSizeOffset}
        onChangeBoxPaddingPx={onChangeBoxPaddingPx}
        onResetBoxPaddingPx={onResetBoxPaddingPx}
        onUpdateBookOptions={onUpdateBookOptions}
        onNotify={onNotify}
      />
    </div>
  );
}
