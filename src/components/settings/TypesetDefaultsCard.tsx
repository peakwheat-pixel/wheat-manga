import { parseTypesetPolicy, TYPESET_DEFAULT_RANGES } from '@/lib/typesetPolicy';
import { PipelineNumber } from './PipelineNumber';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { BUILTIN_SYSTEM_FAMILIES, customFontCssFamily, systemFontCssFamily } from '@/lib/fontLoader';
import { fontDisplayName } from '@/lib/fontFamily';
import type { FontItem } from '@/lib/types';

interface TypesetDefaultsCardProps {
  saveRevision?: number;
  settingsMap: Record<string, unknown>;
  fonts: FontItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
}

export function FontOptionsSelect({
  label,
  value,
  emptyLabel,
  fonts,
  onChange,
}: {
  label: string;
  value: string;
  emptyLabel: string;
  fonts: FontItem[];
  onChange: (val: string) => void;
}) {
  const customFonts = fonts.filter((f) => f.source === 'custom');
  const systemFonts = fonts.filter((f) => f.source === 'system');
  return (
    <div>
      <label className="block text-xs font-medium text-[var(--ink-secondary)]">{label}</label>
      <Select aria-label={label} className="mt-1.5 w-full" value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{emptyLabel}</option>
        {value && !BUILTIN_SYSTEM_FAMILIES.some((f) => f === value)
          && !customFonts.some((f) => customFontCssFamily(f) === value)
          && !systemFonts.some((f) => systemFontCssFamily(f) === value)
          && <option value={value}>未找到 · {value}</option>}
        {customFonts.length > 0 && (
          <optgroup label="外置自定义字体 (fonts/)">
            {customFonts.map((f) => (
              <option key={f.filename} value={customFontCssFamily(f)}>
                {f.name} ({f.format})
              </option>
            ))}
          </optgroup>
        )}
        <optgroup label="常用中文字体">
          {BUILTIN_SYSTEM_FAMILIES.map((fam) => (
            <option key={fam} value={fam}>{fam}</option>
          ))}
        </optgroup>
        {systemFonts.length > 0 && (
          <optgroup label="系统字体">
            {systemFonts.map((f) => (
              <option key={f.filename} value={systemFontCssFamily(f)}>{fontDisplayName(f)}</option>
            ))}
          </optgroup>
        )}
      </Select>
    </div>
  );
}

export function TypesetDefaultsCard({ settingsMap, fonts, onSetSetting, saveRevision }: TypesetDefaultsCardProps) {
  const {
    autoFontEnabled, autoFontSize, defaultStrokeEnabled: strokeEnabled, autoBold,
    fontSizeOffset, boxPaddingPx, defaultFontFamily, narrationFontFamily, sfxFontFamily,
    defaultFontSize, defaultWritingMode, defaultLineHeight, defaultStrokeWidth, defaultStrokeColor,
    defaultTextAlign, defaultBlockAlign, autoTextColor, defaultTextColor,
  } = parseTypesetPolicy(settingsMap);
  const selectTextColor = (color: string) => {
    void onSetSetting('typeset.default_text_color', color);
    if (autoTextColor) void onSetSetting('typeset.auto_text_color', false);
  };

  return (
    <Card className="p-5 space-y-4">
      <div>
        <h2 className="text-base font-semibold text-[var(--ink)]">默认排版样式</h2>
        <p className="mt-1 text-xs text-[var(--ink-muted)]">
          工作台、阅读器和导出共用排版偏好。更改后，已有作品中沿用默认样式的文字也会随之变化。
        </p>
      </div>

      <div className="flex flex-wrap gap-x-6 gap-y-2 text-xs font-medium text-[var(--ink-secondary)]">
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoFontEnabled} onChange={(e) => void onSetSetting('typeset.auto_font_enabled', e.target.checked)} />
          未指定字体时优先用外置字体
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoFontSize} onChange={(e) => void onSetSetting('typeset.auto_font_size', e.target.checked)} />
          按气泡面积自动适配字号
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={strokeEnabled} onChange={(e) => void onSetSetting('typeset.default_stroke_enabled', e.target.checked)} />
          默认描边
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoBold} onChange={(e) => void onSetSetting('typeset.auto_bold', e.target.checked)} />
          全局粗体
        </label>
      </div>

      <div className="grid gap-4 md:grid-cols-3">
        <FontOptionsSelect
          label="对白主字体"
          value={defaultFontFamily}
          emptyLabel={autoFontEnabled ? "自动选择" : "系统默认"}
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.default_font_family', v)}
        />
        <FontOptionsSelect
          label="旁白 / 气泡外字体"
          value={narrationFontFamily}
          emptyLabel="跟随主字体或自动选择"
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.narration_font_family', v)}
        />
        <FontOptionsSelect
          label="拟声词字体"
          value={sfxFontFamily}
          emptyLabel="跟随主字体或自动选择"
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.sfx_font_family', v)}
        />
      </div>

      <div className="grid gap-5 border-t border-[var(--border)] pt-4 md:grid-cols-2 xl:grid-cols-3">
        {autoFontSize
          ? <PipelineNumber saveRevision={saveRevision} key="offset" label="自动字号微调" value={fontSizeOffset} min={-20} max={20} step={1}
              unit=" px" description="在自动适配结果上增减字号。"
              onCommit={(v) => void onSetSetting('typeset.font_size_offset', v)} />
          : <PipelineNumber saveRevision={saveRevision} key="fixed" label="固定字号" value={defaultFontSize} {...TYPESET_DEFAULT_RANGES.fontSize}
              step={1} unit=" px" description="8–180 px。过大可能导致文字超出气泡。"
              onCommit={(v) => void onSetSetting('typeset.default_font_size', v)} />}
        <PipelineNumber saveRevision={saveRevision} label="气泡框扩缩" value={boxPaddingPx} min={-40} max={80} step={1}
          unit=" px" description="负数缩小排版区域，正数扩大。"
          onCommit={(v) => void onSetSetting('typeset.box_padding_px', v)} />
        <PipelineNumber saveRevision={saveRevision} label="默认行高" value={defaultLineHeight} {...TYPESET_DEFAULT_RANGES.lineHeight}
          step={0.05} unit=" 倍" description="范围 0.8–3 倍。"
          onCommit={(v) => void onSetSetting('typeset.default_line_height', v)} />
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认排版方向 / 块对齐</label>
          <div className="mt-1.5 grid grid-cols-2 gap-1.5">
            <Select aria-label="默认排版方向" className="w-full" value={defaultWritingMode} onChange={(e) => void onSetSetting('typeset.default_writing_mode', e.target.value)}>
              <option value="auto">方向: 自动</option>
              <option value="vertical">竖排</option>
              <option value="horizontal">横排</option>
            </Select>
            <Select aria-label="块对齐" className="w-full" value={defaultBlockAlign} onChange={(e) => void onSetSetting('typeset.default_block_align', e.target.value)}>
              <option value="start">块: 起始</option>
              <option value="center">块: 居中</option>
              <option value="end">块: 末尾</option>
            </Select>
          </div>
        </div>


        <label className="text-xs font-medium text-[var(--ink-secondary)]">文字对齐
          <Select className="mt-1.5 w-full" value={defaultTextAlign} onChange={(e) => void onSetSetting('typeset.default_text_align', e.target.value)}>
            <option value="start">靠前</option>
            <option value="center">居中</option>
            <option value="end">靠后</option>
          </Select>
        </label>
        <label className="flex items-center gap-2 text-xs">
          <input type="checkbox" checked={autoTextColor} onChange={(e) => void onSetSetting('typeset.auto_text_color', e.target.checked)} />
          沿用原文字色
        </label>
      </div>
      <div className="grid gap-5 border-t border-[var(--border)] pt-4 md:grid-cols-3">
        <div className="text-xs">默认字色
          <div className="mt-1 flex gap-2">
            <input type="color" aria-label="默认字色" value={defaultTextColor}
              onChange={e => selectTextColor(e.target.value)}
              className="h-9 min-w-10 flex-1 cursor-pointer rounded border border-[var(--border)] p-1" />
            <input aria-label="默认字色十六进制" className="h-9 w-24 rounded border border-[var(--border)] px-2 font-mono"
              key={defaultTextColor} defaultValue={defaultTextColor} maxLength={7} pattern="#?[0-9a-fA-F]{6}"
              title="输入 6 位十六进制色值，例如 #212121"
              onKeyDown={e => { if (e.key === 'Enter') e.currentTarget.blur(); }}
              onBlur={e => {
                const value = e.target.value.trim().replace(/^#/, '');
                if (!/^[0-9a-f]{6}$/i.test(value)) { e.target.value = defaultTextColor; return; }
                if ('#' + value !== defaultTextColor) selectTextColor('#' + value);
              }} />
          </div>
          <p className="mt-1 text-[var(--ink-muted)]">{autoTextColor ? "智能沿用中：黑/灰字使用默认黑字白边，仅彩字/反白字取原色；选色后切为全局固定字色" : "应用于未手动精修的文字"}</p>
        </div>
        <label className="text-xs">描边色
          <input type="color" disabled={!strokeEnabled} value={defaultStrokeColor}
            onChange={(e) => void onSetSetting('typeset.default_stroke_color', e.target.value)}
            className="mt-1 block h-9 w-full cursor-pointer rounded border border-[var(--border)] p-1 disabled:opacity-40" />
        </label>
        {strokeEnabled && <PipelineNumber saveRevision={saveRevision} label="描边宽度" value={defaultStrokeWidth}
          {...TYPESET_DEFAULT_RANGES.strokeWidth} step={0.5} unit=" px"
          description="按页面尺寸缩放，实际最多 8 px。浅字配浅边时自动改用黑边。"
          onCommit={(v) => void onSetSetting('typeset.default_stroke_width', v)} />}
      </div>
    </Card>
  );
}
