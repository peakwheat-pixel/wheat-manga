import { useState } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { Select } from '@/components/ui/Input';
import { FontPicker } from '@/components/workbench/FontPicker';
import { NumericStepperInput } from '@/components/workbench/NumericStepperInput';
import type { BookSummary, FontItem, LanguageHint, SfxPolicy } from '@/lib/types';
import type { TypesetPolicy } from '@/lib/typesetPolicy';

interface WorkbenchTranslationAdvancedProps {
  activeBook: BookSummary | null;
  fonts: FontItem[];
  typesetPolicy: TypesetPolicy;
  settingsMap: Record<string, unknown>;
  disabled: boolean;
  onUpdateSetting: (key: string, value: unknown) => void;
  onChangeFontSizeOffset: (val: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (val: number) => void;
  onResetBoxPaddingPx: () => void;
  onUpdateBookOptions?: (languageHint: LanguageHint, sfxPolicy: SfxPolicy) => void;
  /** 透传给字体选择器：外置字体加载失败时提示 */
  onNotify?: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchTranslationAdvanced(props: WorkbenchTranslationAdvancedProps) {
  const {
    activeBook, fonts, typesetPolicy, settingsMap, disabled,
    onUpdateSetting, onChangeFontSizeOffset, onResetFontSizeOffset,
    onChangeBoxPaddingPx, onResetBoxPaddingPx, onUpdateBookOptions, onNotify,
  } = props;

  const [advFontsOpen, setAdvFontsOpen] = useState(false);
  const [pipeOpen, setPipeOpen] = useState(false);

  // 库里存了非数值时回退默认值，否则滑块显示 NaN
  const confRaw = Number(settingsMap['detector.conf_threshold'] ?? 0.28);
  const detectorConf = Number.isFinite(confRaw) ? confRaw : 0.28;
  const dilateRaw = Number(settingsMap['inpaint.mask_dilate_offset'] ?? 0);
  const dilateOffset = Number.isFinite(dilateRaw) ? dilateRaw : 0;
  const autoExtractGlossary = settingsMap['glossary.auto_extract_on_book_run'] === undefined
    ? true
    : Boolean(settingsMap['glossary.auto_extract_on_book_run']);

  return (
    <div className="space-y-2">
      {/* 进阶字体与气泡排版 */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <button
          type="button"
          onClick={() => setAdvFontsOpen((v) => !v)}
          className="flex w-full items-center justify-between px-3 py-2 text-left text-xs font-semibold text-[var(--ink)] hover:bg-[var(--surface-muted)] cursor-pointer"
        >
          <span>进阶字体与气泡框微调</span>
          {advFontsOpen ? <ChevronDown className="h-3.5 w-3.5 text-[var(--ink-muted)]" /> : <ChevronRight className="h-3.5 w-3.5 text-[var(--ink-muted)]" />}
        </button>

        {advFontsOpen && (
          <div className="space-y-2.5 border-t border-[var(--border)] p-3 text-xs">
            <label className="flex items-center gap-2 text-[var(--ink-secondary)] cursor-pointer">
              <input
                type="checkbox"
                checked={typesetPolicy.autoFontEnabled}
                onChange={(e) => onUpdateSetting('typeset.auto_font_enabled', e.target.checked)}
              />
              自动字体择优（外置 fonts/ 优先）
            </label>
            <label className="flex items-center gap-2 text-[var(--ink-secondary)] cursor-pointer">
              <input
                type="checkbox"
                checked={typesetPolicy.autoBold}
                onChange={(e) => onUpdateSetting('typeset.auto_bold', e.target.checked)}
              />
              全局自动粗体渲染
            </label>

            <div className="space-y-1">
              <span className="text-[var(--ink-muted)]">旁白 / 气泡外专用字体</span>
              <FontPicker
                value={typesetPolicy.narrationFontFamily || null}
                fonts={fonts}
                alignRight
                emptyLabel="跟随对白主字体（或自动宋/楷）"
                onChange={(v) => onUpdateSetting('typeset.narration_font_family', v ?? '')}
                onNotify={onNotify}
              />
            </div>

            <div className="space-y-1">
              <span className="text-[var(--ink-muted)]">拟声词专用字体</span>
              <FontPicker
                value={typesetPolicy.sfxFontFamily || null}
                fonts={fonts}
                alignRight
                emptyLabel="跟随对白主字体（或自动粗/手写）"
                onChange={(v) => onUpdateSetting('typeset.sfx_font_family', v ?? '')}
                onNotify={onNotify}
              />
            </div>

            <div className="space-y-1.5 border-t border-[var(--border)] pt-2">
              <span className="block text-[var(--ink-muted)]">实时全局偏移（与画布顶栏同步）</span>
              <div className="flex flex-wrap gap-1.5">
                <NumericStepperInput
                  label="气泡框"
                  value={typesetPolicy.boxPaddingPx}
                  min={-40}
                  max={80}
                  step={2}
                  unit="px"
                  onChange={onChangeBoxPaddingPx}
                  onReset={onResetBoxPaddingPx}
                />
                {typesetPolicy.autoFontSize && <NumericStepperInput
                  label="字号"
                  value={typesetPolicy.fontSizeOffset}
                  min={-20}
                  max={20}
                  step={1}
                  unit="px"
                  onChange={onChangeFontSizeOffset}
                  onReset={onResetFontSizeOffset}
                />}
              </div>
            </div>
          </div>
        )}
      </div>

      {/* 当前卷检测与翻译参数 */}
      <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)]">
        <button
          type="button"
          onClick={() => setPipeOpen((v) => !v)}
          className="flex w-full items-center justify-between px-3 py-2 text-left text-xs font-semibold text-[var(--ink)] hover:bg-[var(--surface-muted)] cursor-pointer"
        >
          <span>当前卷检测与翻译参数</span>
          {pipeOpen ? <ChevronDown className="h-3.5 w-3.5 text-[var(--ink-muted)]" /> : <ChevronRight className="h-3.5 w-3.5 text-[var(--ink-muted)]" />}
        </button>

        {pipeOpen && (
          <div className="space-y-2.5 border-t border-[var(--border)] p-3 text-xs">
            {activeBook && onUpdateBookOptions && (
              <div className="grid grid-cols-2 gap-2">
                <label className="space-y-1">
                  <span className="text-[var(--ink-muted)]">原文语言</span>
                  <Select
                    className="h-8 text-xs"
                    disabled={disabled}
                    value={activeBook.language_hint}
                    onChange={(e) => onUpdateBookOptions(e.target.value as LanguageHint, activeBook.sfx_policy)}
                  >
                    <option value="auto">自动检测</option>
                    <option value="ja">日漫 (竖排优先)</option>
                    <option value="ko">韩漫 (横排优先)</option>
                    <option value="en">英漫 (横排优先)</option>
                  </Select>
                </label>
                <label className="space-y-1">
                  <span className="text-[var(--ink-muted)]">拟声词策略</span>
                  <Select
                    className="h-8 text-xs"
                    disabled={disabled}
                    value={activeBook.sfx_policy}
                    onChange={(e) => onUpdateBookOptions(activeBook.language_hint, e.target.value as SfxPolicy)}
                  >
                    <option value="skip">跳过拟声词</option>
                    <option value="translate">一并翻译</option>
                  </Select>
                </label>
              </div>
            )}

            <div>
              <div className="flex justify-between text-[var(--ink-secondary)]">
                <span>检测置信度阈值</span>
                <span className="font-mono">{detectorConf.toFixed(2)}</span>
              </div>
              <input
                type="range"
                min={0.15}
                max={0.65}
                step={0.01}
                value={detectorConf}
                onChange={(e) => onUpdateSetting('detector.conf_threshold', Number(Number(e.target.value).toFixed(2)))}
                className="mt-1 h-1.5 w-full cursor-pointer accent-[var(--accent)]"
              />
              <p className="mt-1 text-[11px] text-[var(--ink-muted)]">仅对主力模型生效；备选检测器以它自己 model.json 里的阈值为准。</p>
            </div>

            <div>
              <div className="flex justify-between text-[var(--ink-secondary)]">
                <span>擦除掩膜膨胀微调</span>
                <span className="font-mono">{dilateOffset >= 0 ? `+${dilateOffset}` : dilateOffset} px</span>
              </div>
              <input
                type="range"
                min={-6}
                max={12}
                step={1}
                value={dilateOffset}
                onChange={(e) => onUpdateSetting('inpaint.mask_dilate_offset', Number(e.target.value))}
                className="mt-1 h-1.5 w-full cursor-pointer accent-[var(--accent)]"
              />
            </div>

            <label className="flex items-center gap-2 text-[var(--ink-secondary)] cursor-pointer">
              <input
                type="checkbox"
                checked={autoExtractGlossary}
                onChange={(e) => onUpdateSetting('glossary.auto_extract_on_book_run', e.target.checked)}
              />
              整卷运行时自动提取待确认术语表
            </label>
          </div>
        )}
      </div>
    </div>
  );
}
