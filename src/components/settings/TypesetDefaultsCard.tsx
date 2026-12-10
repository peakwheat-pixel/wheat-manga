import { useEffect, useState } from 'react';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import { BUILTIN_SYSTEM_FAMILIES, customFontCssFamily, systemFontCssFamily } from '@/lib/fontLoader';
import { fontDisplayName } from '@/lib/fontFamily';
import type { FontItem } from '@/lib/types';

interface TypesetDefaultsCardProps {
  settingsMap: Record<string, unknown>;
  fonts: FontItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
}

function FontOptionsSelect({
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
      <Select className="mt-1.5 w-full" value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{emptyLabel}</option>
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

export function TypesetDefaultsCard({ settingsMap, fonts, onSetSetting }: TypesetDefaultsCardProps) {
  const autoFontEnabled = settingsMap['typeset.auto_font_enabled'] === undefined ? true : Boolean(settingsMap['typeset.auto_font_enabled']);
  const autoFontSize = settingsMap['typeset.auto_font_size'] === undefined ? true : Boolean(settingsMap['typeset.auto_font_size']);
  const strokeEnabled = settingsMap['typeset.default_stroke_enabled'] === undefined ? true : Boolean(settingsMap['typeset.default_stroke_enabled']);
  const autoBold = Boolean(settingsMap['typeset.auto_bold']);
  const fontSizeOffset = Number(settingsMap['typeset.font_size_offset'] ?? 0);
  const boxPaddingPx = Number(settingsMap['typeset.box_padding_px'] ?? 0);

  const defaultFontFamily = String(settingsMap['typeset.default_font_family'] ?? '');
  const narrationFontFamily = String(settingsMap['typeset.narration_font_family'] ?? '');
  const sfxFontFamily = String(settingsMap['typeset.sfx_font_family'] ?? '');
  const defaultFontSize = String(settingsMap['typeset.default_font_size'] ?? '26');
  const defaultWritingMode = String(settingsMap['typeset.default_writing_mode'] ?? 'auto');
  const defaultLineHeight = String(settingsMap['typeset.default_line_height'] ?? '1.15');
  const defaultStrokeWidth = String(settingsMap['typeset.default_stroke_width'] ?? '3');
  const defaultStrokeColor = String(settingsMap['typeset.default_stroke_color'] ?? '#ffffff');
  const defaultTextAlign = String(settingsMap['typeset.default_text_align'] ?? 'center');
  const defaultBlockAlign = String(settingsMap['typeset.default_block_align'] ?? 'center');

  const [offsetDraft, setOffsetDraft] = useState(fontSizeOffset);
  const [boxPadDraft, setBoxPadDraft] = useState(boxPaddingPx);
  const [fsDraft, setFsDraft] = useState(defaultFontSize);
  const [lhDraft, setLhDraft] = useState(defaultLineHeight);
  const [swDraft, setSwDraft] = useState(defaultStrokeWidth);
  const [scDraft, setScDraft] = useState(defaultStrokeColor);

  useEffect(() => { setOffsetDraft(fontSizeOffset); setBoxPadDraft(boxPaddingPx); }, [fontSizeOffset, boxPaddingPx]);
  useEffect(() => {
    setFsDraft(defaultFontSize);
    setLhDraft(defaultLineHeight);
    setSwDraft(defaultStrokeWidth);
    setScDraft(defaultStrokeColor);
  }, [defaultFontSize, defaultLineHeight, defaultStrokeWidth, defaultStrokeColor]);

  return (
    <Card className="p-5 space-y-4">
      <div>
        <h2 className="text-base font-semibold text-[var(--ink)]">自动字体与默认排版样式</h2>
        <p className="mt-1 text-xs text-[var(--ink-muted)]">
          外置 fonts/ 优先并支持对白/旁白/拟声词分流；仅作用于未手工指定且未锁定的气泡，工作台/阅读器/导出 100% 同源一致。
        </p>
      </div>

      <div className="flex flex-wrap gap-x-6 gap-y-2 text-xs font-medium text-[var(--ink-secondary)]">
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoFontEnabled} onChange={(e) => void onSetSetting('typeset.auto_font_enabled', e.target.checked)} />
          自动字体择优（外置 fonts/ 优先）
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoFontSize} onChange={(e) => void onSetSetting('typeset.auto_font_size', e.target.checked)} />
          按气泡面积自动适配字号
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={strokeEnabled} onChange={(e) => void onSetSetting('typeset.default_stroke_enabled', e.target.checked)} />
          默认白边保护（参照 Saber 样式）
        </label>
        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" checked={autoBold} onChange={(e) => void onSetSetting('typeset.auto_bold', e.target.checked)} />
          自动粗体渲染
        </label>
      </div>

      <div className="grid gap-4 md:grid-cols-3">
        <FontOptionsSelect
          label="对白主字体"
          value={defaultFontFamily}
          emptyLabel="自动择优（外置 fonts/ → 思源黑体）"
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.default_font_family', v)}
        />
        <FontOptionsSelect
          label="旁白 / 气泡外字体"
          value={narrationFontFamily}
          emptyLabel="跟随对白主字体（或自动匹配宋/楷）"
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.narration_font_family', v)}
        />
        <FontOptionsSelect
          label="拟声词字体"
          value={sfxFontFamily}
          emptyLabel="跟随对白主字体（或自动匹配艺术/粗体）"
          fonts={fonts}
          onChange={(v) => void onSetSetting('typeset.sfx_font_family', v)}
        />
      </div>

      <div className="grid gap-4 border-t border-[var(--border)] pt-3 md:grid-cols-4">
        <div>
          <div className="flex items-center justify-between text-xs font-medium text-[var(--ink-secondary)]">
            <span>全局自动字号微调</span>
            <span className="font-mono text-[var(--ink)]">{offsetDraft > 0 ? `+${offsetDraft}` : offsetDraft} px</span>
          </div>
          <input
            type="range"
            min={-20}
            max={20}
            step={1}
            value={offsetDraft}
            onChange={(e) => setOffsetDraft(Number(e.target.value))}
            onPointerUp={() => offsetDraft !== fontSizeOffset && void onSetSetting('typeset.font_size_offset', offsetDraft)}
            onBlur={() => offsetDraft !== fontSizeOffset && void onSetSetting('typeset.font_size_offset', offsetDraft)}
            onKeyUp={() => offsetDraft !== fontSizeOffset && void onSetSetting('typeset.font_size_offset', offsetDraft)}
            className="mt-2 h-1.5 w-full cursor-pointer accent-[var(--accent)]"
          />
          <p className="mt-1 text-[11px] text-[var(--ink-muted)]">全局字号正负偏移（-20 ~ +20 px）。</p>
        </div>

        <div>
          <div className="flex items-center justify-between text-xs font-medium text-[var(--ink-secondary)]">
            <span>全局气泡框大小调整</span>
            <span className="font-mono text-[var(--ink)]">{boxPadDraft > 0 ? `+${boxPadDraft}` : boxPadDraft} px</span>
          </div>
          <input
            type="range"
            min={-40}
            max={80}
            step={2}
            value={boxPadDraft}
            onChange={(e) => setBoxPadDraft(Number(e.target.value))}
            onPointerUp={() => boxPadDraft !== boxPaddingPx && void onSetSetting('typeset.box_padding_px', boxPadDraft)}
            onBlur={() => boxPadDraft !== boxPaddingPx && void onSetSetting('typeset.box_padding_px', boxPadDraft)}
            onKeyUp={() => boxPadDraft !== boxPaddingPx && void onSetSetting('typeset.box_padding_px', boxPadDraft)}
            className="mt-2 h-1.5 w-full cursor-pointer accent-[var(--accent)]"
          />
          <p className="mt-1 text-[11px] text-[var(--ink-muted)]">全局气泡范围等向扩缩（-40 ~ +80 px）。</p>
        </div>

        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认排版方向 / 块对齐</label>
          <div className="mt-1.5 grid grid-cols-2 gap-1.5">
            <Select className="w-full" value={defaultWritingMode} onChange={(e) => void onSetSetting('typeset.default_writing_mode', e.target.value)}>
              <option value="auto">方向: 自动</option>
              <option value="vertical">竖排</option>
              <option value="horizontal">横排</option>
            </Select>
            <Select className="w-full" value={defaultBlockAlign} onChange={(e) => void onSetSetting('typeset.default_block_align', e.target.value)}>
              <option value="start">块: 起始</option>
              <option value="center">块: 居中</option>
              <option value="end">块: 末尾</option>
            </Select>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-2">
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">固定字号 / 对齐</label>
            <div className="mt-1.5 flex gap-1">
              <Input
                className="w-16" type="number" min={8} max={180} disabled={autoFontSize} value={fsDraft}
                onChange={(e) => setFsDraft(e.target.value)}
                onBlur={() => {
                  const n = Number(fsDraft);
                  const c = Number.isFinite(n) ? Math.min(180, Math.max(8, n)) : 26;
                  setFsDraft(String(c));
                  if (String(c) !== defaultFontSize) void onSetSetting('typeset.default_font_size', c);
                }}
              />
              <Select className="flex-1" value={defaultTextAlign} onChange={(e) => void onSetSetting('typeset.default_text_align', e.target.value)}>
                <option value="start">靠前</option>
                <option value="center">居中</option>
                <option value="end">靠后</option>
              </Select>
            </div>
          </div>
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">默认行高</label>
            <Input
              className="mt-1.5" type="number" step={0.05} min={0.8} max={2.5} value={lhDraft}
              onChange={(e) => setLhDraft(e.target.value)}
              onBlur={() => {
                const n = Number(lhDraft);
                const clamped = Number.isFinite(n) ? Math.min(2.5, Math.max(0.8, n)) : 1.15;
                setLhDraft(String(clamped));
                if (String(clamped) !== defaultLineHeight) void onSetSetting('typeset.default_line_height', clamped);
              }}
            />
          </div>
        </div>
      </div>

      <div className="grid grid-cols-2 gap-3 md:w-64">
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">描边宽</label>
          <Input
            className="mt-1" type="number" step={0.5} min={0} max={10} disabled={!strokeEnabled} value={swDraft}
            onChange={(e) => setSwDraft(e.target.value)}
            onBlur={() => {
              const n = Number(swDraft);
              const clamped = Number.isFinite(n) ? Math.min(10, Math.max(0, n)) : 3;
              setSwDraft(String(clamped));
              if (String(clamped) !== defaultStrokeWidth) void onSetSetting('typeset.default_stroke_width', clamped);
            }}
          />
        </div>
        <div>
          <label className="block text-xs font-medium text-[var(--ink-secondary)]">描边色</label>
          <input
            type="color" disabled={!strokeEnabled} value={scDraft}
            onChange={(e) => setScDraft(e.target.value)}
            onBlur={() => { if (scDraft !== defaultStrokeColor) void onSetSetting('typeset.default_stroke_color', scDraft); }}
            className="mt-1 h-9 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5 disabled:opacity-50"
          />
        </div>
      </div>
    </Card>
  );
}
