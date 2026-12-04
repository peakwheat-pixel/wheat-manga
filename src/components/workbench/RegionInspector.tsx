import { useEffect, useState } from 'react';
import { Eraser, Languages, Lock, Merge, RotateCcw, Trash2, Unlock, WrapText } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { BUILTIN_SYSTEM_FAMILIES, customFontCssFamily, ensureCustomFontLoaded, systemFontCssFamily } from '@/lib/fontLoader';
import type { FontItem, RegionItem } from '@/lib/types';

interface RegionInspectorProps {
  regions: RegionItem[];
  selectedIds: string[];
  fonts: FontItem[];
  pageLocked: boolean;
  busyRegionId: string | null;
  onUpdateRegion: (next: RegionItem) => void;
  onSmartBreak: (regionId: string) => void;
  onStripBreaks: (regionId: string) => void;
  onReInpaint: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
  onMergeSelected: () => void;
  onDeleteSelected: () => void;
}

export function RegionInspector(props: RegionInspectorProps) {
  const {
    regions, selectedIds, fonts, pageLocked, busyRegionId,
    onUpdateRegion, onSmartBreak, onStripBreaks, onReInpaint, onRetranslate,
    onMergeSelected, onDeleteSelected,
  } = props;

  const selectedIndex = regions.findIndex((r) => r.id === selectedIds[0]);
  const region = selectedIds.length === 1 && selectedIndex >= 0 ? regions[selectedIndex] : null;
  const [draftTr, setDraftTr] = useState('');
  const [draftSrc, setDraftSrc] = useState('');

  useEffect(() => {
    setDraftTr(region?.translated_text ?? '');
    setDraftSrc(region?.source_text ?? '');
  }, [region?.id, region?.translated_text, region?.source_text]);

  if (selectedIds.length >= 2) {
    return (
      <div className="space-y-3 p-3 text-xs">
        <div className="rounded-lg border border-amber-300 bg-amber-50 p-3 text-amber-900">
          已选中 <strong>{selectedIds.length}</strong> 个气泡框。可在画布右键或点击下方按钮合并为单个气泡（自动合并外接矩形并拼接文本）。
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="primary" disabled={pageLocked} onClick={onMergeSelected}>
            <Merge className="h-3.5 w-3.5" />
            合并所选气泡
          </Button>
          <Button size="sm" variant="danger" disabled={pageLocked} onClick={onDeleteSelected}>
            <Trash2 className="h-3.5 w-3.5" />
            删除所选
          </Button>
        </div>
      </div>
    );
  }

  if (!region) {
    return (
      <div className="p-4 text-xs leading-relaxed text-[var(--ink-muted)]">
        请在画布单击选中一个气泡开始精修，或按住 <kbd className="rounded border px-1">Shift</kbd> 多选后合并；也可切换到工具栏「划框新建」或「钉选问题」模式。
      </div>
    );
  }

  const busy = busyRegionId === region.id;
  const anyLock = region.translation_locked || region.inpaint_locked || region.region_locked;
  const patch = (fields: Partial<RegionItem>) => onUpdateRegion({ ...region, ...fields });
  const customFonts = fonts.filter((f) => f.source === 'custom');
  const systemFonts = fonts.filter((f) => f.source === 'system').slice(0, 60);

  return (
    <div className="space-y-3 overflow-y-auto p-3 text-xs">
      {pageLocked && (
        <div className="rounded border border-amber-300 bg-amber-50 px-2.5 py-1.5 text-amber-800">
          当前页已开启整页锁定（page_locked），精修写入已禁用，请先在顶部工具栏解锁。
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <div className="flex items-center gap-1.5">
          <span className="font-mono font-bold text-[var(--accent)]">气泡 #{selectedIndex + 1}</span>
          {region.manual_edited && <Badge tone="accent">已精修</Badge>}
        </div>
        <div className="flex flex-wrap gap-1">
          {([
            ['translation_locked', '译锁'],
            ['inpaint_locked', '擦锁'],
            ['region_locked', '框锁'],
          ] as const).map(([key, label]) => {
            const locked = region[key];
            return (
              <Button
                key={key}
                size="sm"
                variant={locked ? 'primary' : 'outline'}
                disabled={pageLocked}
                onClick={() => patch({ [key]: !locked })}
              >
                {locked ? <Lock className="h-3 w-3" /> : <Unlock className="h-3 w-3" />}
                {label}
              </Button>
            );
          })}
        </div>
      </div>

      <div className="space-y-1">
        <div className="flex items-center justify-between">
          <span className="font-medium text-[var(--ink)]">译文编辑</span>
          <div className="flex gap-1">
            <Button size="sm" variant="ghost" disabled={pageLocked} onClick={() => onSmartBreak(region.id)} title="中文避头尾标点智能断行">
              <WrapText className="h-3 w-3" />
              避头尾断行
            </Button>
            <Button size="sm" variant="ghost" disabled={pageLocked} onClick={() => onStripBreaks(region.id)} title="清除手动换行">
              <RotateCcw className="h-3 w-3" />
              去换行
            </Button>
          </div>
        </div>
        <textarea
          rows={4}
          disabled={pageLocked}
          value={draftTr}
          onChange={(e) => setDraftTr(e.target.value)}
          onBlur={() => {
            if (draftTr !== region.translated_text) {
              patch({ translated_text: draftTr, manual_edited: true });
            }
          }}
          className="w-full rounded-md border border-[var(--border)] bg-[var(--surface)] p-2 text-xs text-[var(--ink)] focus:outline-2 focus:outline-[var(--accent)]"
          placeholder="输入翻译文本..."
        />
      </div>

      <details className="rounded border border-[var(--border)] p-2">
        <summary className="cursor-pointer text-[var(--ink-muted)]">原文内容（点击编辑）</summary>
        <textarea
          rows={2}
          disabled={pageLocked}
          value={draftSrc}
          onChange={(e) => setDraftSrc(e.target.value)}
          onBlur={() => {
            if (draftSrc !== region.source_text) {
              patch({ source_text: draftSrc, manual_edited: true });
            }
          }}
          className="mt-1.5 w-full rounded border border-[var(--border)] bg-[var(--surface)] p-1.5 text-xs"
        />
      </details>

      <div className="grid grid-cols-2 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">排版方向</span>
          <Select disabled={pageLocked} value={region.writing_mode} onChange={(e) => patch({ writing_mode: e.target.value as 'vertical' | 'horizontal' })}>
            <option value="vertical">竖排 (vertical-rl)</option>
            <option value="horizontal">横排 (horizontal)</option>
          </Select>
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">对齐方式</span>
          <Select disabled={pageLocked} value={region.text_align} onChange={(e) => patch({ text_align: e.target.value })}>
            <option value="start">靠前对齐</option>
            <option value="center">居中对齐</option>
            <option value="end">靠后对齐</option>
          </Select>
        </label>
      </div>

      <label className="block space-y-1">
        <span className="text-[var(--ink-muted)]">字体选择（支持 fonts/ 外置与系统字体）</span>
        <Select
          disabled={pageLocked}
          value={region.font_family ?? ''}
          onChange={async (e) => {
            const val = e.target.value;
            if (!val) {
              patch({ font_family: null });
              return;
            }
            const custom = customFonts.find((f) => customFontCssFamily(f) === val);
            if (custom) {
              await ensureCustomFontLoaded(custom).catch(() => undefined);
            }
            patch({ font_family: val });
          }}
        >
          <option value="">默认黑体回退</option>
          {customFonts.length > 0 && (
            <optgroup label="外置自定义字体 (fonts/)">
              {customFonts.map((f) => (
                <option key={f.filename} value={customFontCssFamily(f)}>{f.name} ({f.format})</option>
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
                <option key={f.filename} value={systemFontCssFamily(f)}>{f.name}</option>
              ))}
            </optgroup>
          )}
        </Select>
      </label>

      <div className="grid grid-cols-3 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字号(px)</span>
          <Input type="number" min={8} max={180} disabled={pageLocked} value={region.font_size ?? ''} placeholder="自动" onChange={(e) => patch({ font_size: e.target.value ? Number(e.target.value) : null })} />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">行高</span>
          <Input type="number" step={0.05} min={0.8} max={2.5} disabled={pageLocked} value={region.line_height} onChange={(e) => patch({ line_height: Number(e.target.value) || 1.25 })} />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">旋转(deg)</span>
          <Input type="number" min={-180} max={180} disabled={pageLocked} value={region.rotation} onChange={(e) => patch({ rotation: Number(e.target.value) || 0 })} />
        </label>
      </div>

      <div className="grid grid-cols-3 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字色</span>
          <input type="color" disabled={pageLocked} value={region.text_color || '#000000'} onChange={(e) => patch({ text_color: e.target.value })} className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5" />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边色</span>
          <input type="color" disabled={pageLocked} value={region.stroke_color || '#ffffff'} onChange={(e) => patch({ stroke_color: e.target.value, stroke_width: region.stroke_width || 1.5 })} className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5" />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边宽</span>
          <Input type="number" step={0.5} min={0} max={10} disabled={pageLocked} value={region.stroke_width} onChange={(e) => patch({ stroke_width: Math.max(0, Number(e.target.value) || 0) })} />
        </label>
      </div>

      <div className="flex flex-wrap items-center gap-3 text-[var(--ink-secondary)]">
        <label className="inline-flex items-center gap-1 cursor-pointer">
          <input type="checkbox" disabled={pageLocked} checked={region.in_bubble} onChange={(e) => patch({ in_bubble: e.target.checked })} />
          气泡内
        </label>
        <label className="inline-flex items-center gap-1 cursor-pointer">
          <input type="checkbox" disabled={pageLocked} checked={region.is_sfx} onChange={(e) => patch({ is_sfx: e.target.checked })} />
          拟声词
        </label>
      </div>

      <div className="flex flex-wrap gap-1.5 border-t border-[var(--border)] pt-2">
        <Button size="sm" variant="outline" disabled={pageLocked || busy || region.inpaint_locked} onClick={() => onReInpaint(region.id)}>
          <Eraser className="h-3 w-3" />
          强制重擦
        </Button>
        <Button size="sm" variant="outline" disabled={pageLocked || busy || region.translation_locked} onClick={() => onRetranslate(region.id)}>
          <Languages className="h-3 w-3" />
          重译
        </Button>
        <Button size="sm" variant="danger" disabled={pageLocked || anyLock} onClick={onDeleteSelected}>
          <Trash2 className="h-3 w-3" />
          删除
        </Button>
      </div>
    </div>
  );
}
