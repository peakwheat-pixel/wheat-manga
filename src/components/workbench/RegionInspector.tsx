import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  Lock,
  Merge,
  RotateCcw,
  Trash2,
  Unlock,
  WrapText,
} from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { FontPicker } from '@/components/workbench/FontPicker';
import { RegionActionFooter } from '@/components/workbench/RegionActionFooter';
import { RegionStyleFields } from '@/components/workbench/RegionStyleFields';
import { selectionHasLockedRegion } from '@/components/workbench/regionLockCheck';
import { composeRegionPatch, type RegionUpdate } from '@/components/workbench/regionPatch';
import { useInspectorDraft } from '@/components/workbench/useInspectorDraft';
import { WorkbenchTranslationSettings } from '@/components/workbench/WorkbenchTranslationSettings';
import {
  DEFAULT_TYPESET_POLICY,
  firstEditStyle, resolveEffectiveWritingMode, resolveEffectiveTextAlign,
  type TypesetPolicy,
} from '@/lib/typesetPolicy';
import type { BookSummary, FontItem, LanguageHint, RegionItem, SfxPolicy } from '@/lib/types';
import { cn } from '@/lib/utils';

interface RegionInspectorProps {
  activeBook: BookSummary | null;
  hasActivePage: boolean;
  regions: RegionItem[];
  selectedIds: string[];
  fonts: FontItem[];
  typesetPolicy?: TypesetPolicy;
  settingsMap: Record<string, unknown>;
  pageLocked: boolean;
  running: boolean;
  canQueueLayout: boolean;
  busyRegionId: string | null;
  onUpdateRegion: RegionUpdate;
  onLivePreviewChange: (region: RegionItem | null) => void;
  registerFlush?: (fn: (() => Promise<void>) | null) => void;
  onApplyStyleToPage: (region: RegionItem, includeFontSize?: boolean) => Promise<void> | void;
  onSmartBreak: (regionId: string) => void;
  onStripBreaks: (regionId: string) => void;
  onReInpaint: (regionId: string, engine?: 'lama' | 'http_plugin') => void;
  onOcrRegion?: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
  hasHttpInpaint?: boolean;
  onMergeSelected: () => void;
  onDeleteSelected: () => void;
  onUpdateSetting: (key: string, value: unknown) => void;
  onChangeFontSizeOffset: (val: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (val: number) => void;
  onResetBoxPaddingPx: () => void;
  onApplyTypesetToAll: (scope: 'page' | 'book', overrideManual: boolean) => void;
  onUpdateBookOptions?: (languageHint: LanguageHint, sfxPolicy: SfxPolicy) => void;
  /** 透传给字体选择器：外置字体加载失败时提示 */
  onNotify?: (kind: 'info' | 'error', text: string) => void;
}

export function RegionInspector(props: RegionInspectorProps) {
  const {
    activeBook, hasActivePage, regions, selectedIds, fonts, typesetPolicy = DEFAULT_TYPESET_POLICY, settingsMap,
    pageLocked, running, canQueueLayout, busyRegionId, onUpdateRegion, onLivePreviewChange, registerFlush,
    onApplyStyleToPage, onSmartBreak, onStripBreaks, onReInpaint, onOcrRegion, onRetranslate,
    hasHttpInpaint = false, onMergeSelected, onDeleteSelected, onUpdateSetting,
    onChangeFontSizeOffset, onResetFontSizeOffset, onChangeBoxPaddingPx, onResetBoxPaddingPx,
    onApplyTypesetToAll, onUpdateBookOptions, onNotify,
  } = props;

  const selectedIndex = regions.findIndex((r) => r.id === selectedIds[0]);
  const region = selectedIds.length === 1 && selectedIndex >= 0 ? regions[selectedIndex] : null;
  const {
    draftTr, draftSrc, draftStyle, updateTranslation, updateSource, updateStyle, flush, compositionStart, compositionEnd,
  } = useInspectorDraft({ region, typesetPolicy, onUpdateRegion, onLivePreviewChange, registerFlush });

  const disabled = pageLocked || running;
  const layoutDisabled = pageLocked || (running && !canQueueLayout);
  // 所选里含加锁框：合并 / 删除按钮与键盘路径一样前置禁用
  const selectionLocked = selectionHasLockedRegion(regions, selectedIds);

  if (selectedIds.length >= 2) {
    return (
      <div className="space-y-3 p-3 text-xs">
        <div className="rounded-lg border border-amber-300 bg-amber-50 p-3 text-amber-900">
          已选中 <strong>{selectedIds.length}</strong> 个气泡框。可合并为单个气泡（自动合并外接矩形并拼接文本）。
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="primary" disabled={disabled || selectionLocked} onClick={onMergeSelected}>
            <Merge className="h-3.5 w-3.5" />
            合并所选气泡
          </Button>
          <Button size="sm" variant="danger" disabled={disabled || selectionLocked} onClick={onDeleteSelected}>
            <Trash2 className="h-3.5 w-3.5" />
            删除所选
          </Button>
        </div>
      </div>
    );
  }

  if (!region) {
    return (
      <WorkbenchTranslationSettings
        activeBook={activeBook}
        hasActivePage={hasActivePage}
        fonts={fonts}
        typesetPolicy={typesetPolicy}
        settingsMap={settingsMap}
        disabled={running}
        onUpdateSetting={onUpdateSetting}
        onChangeFontSizeOffset={onChangeFontSizeOffset}
        onResetFontSizeOffset={onResetFontSizeOffset}
        onChangeBoxPaddingPx={onChangeBoxPaddingPx}
        onResetBoxPaddingPx={onResetBoxPaddingPx}
        onApplyToAll={onApplyTypesetToAll}
        onUpdateBookOptions={onUpdateBookOptions}
        onNotify={onNotify}
      />
    );
  }

  let reviewStatus: string | undefined;
  try { reviewStatus = JSON.parse(region.style_json)?.review_status; } catch { /* 旧样式可能无效 */ }
  const busy = busyRegionId === region.id;
  const anyLock = region.translation_locked || region.inpaint_locked || region.region_locked;
  const commitPatch = async (apply: (base: RegionItem) => RegionItem) => {
    // flush 同步把草稿交给队列，按钮修改随后基于队列里的最新行入队。
    await Promise.all([flush(), onUpdateRegion(region, apply)]);
  };
  const patch = (fields: Partial<RegionItem>) => commitPatch((base) => {
    return composeRegionPatch(base, firstEditStyle(base, typesetPolicy), fields);
  });
  const syncableCount = regions.filter((r) => !r.region_locked).length;

  return (
    <div className="space-y-2.5 overflow-y-auto p-3 text-xs">
      {layoutDisabled && (
        <div className="rounded border border-amber-300 bg-amber-50 px-2.5 py-1.5 text-amber-800">
          {running ? '正在加载或处理，请稍候。' : '当前页已开启整页锁定（page_locked），请先解锁再精修。'}
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <div className="flex items-center gap-1.5">
          <span className="font-mono font-bold text-[var(--accent)]">气泡 #{selectedIndex + 1}</span>
          {['pending', 'failed'].includes(reviewStatus ?? '') && <Badge tone="accent">初稿待校对</Badge>}
          {region.manual_edited && <Badge tone="accent">已精修</Badge>}
        </div>
        <div className="flex flex-wrap gap-1">
          {([['translation_locked', '译锁'], ['inpaint_locked', '擦锁'], ['region_locked', '框锁']] as const).map(([key, label]) => {
            const locked = region[key];
            return (
              <Button
                key={key} size="sm" variant={locked ? 'primary' : 'outline'} className="h-7 px-2 text-[11px]"
                disabled={disabled}
                onClick={() => void commitPatch((base) => ({ ...base, [key]: !base[key] }))}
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
            <Button size="sm" variant="ghost" className="h-6 px-1.5 text-[11px]" disabled={disabled} onClick={async () => { await flush(); onSmartBreak(region.id); }} title="中文避头尾标点智能断行">
              <WrapText className="h-3 w-3" />
              避头尾断行
            </Button>
            <Button size="sm" variant="ghost" className="h-6 px-1.5 text-[11px]" disabled={disabled} onClick={async () => { await flush(); onStripBreaks(region.id); }} title="清除手动换行">
              <RotateCcw className="h-3 w-3" />
              去换行
            </Button>
          </div>
        </div>
        <textarea
          rows={4}
          data-nm-translation-input="true"
          disabled={disabled}
          value={draftTr}
          onChange={(e) => updateTranslation(e.target.value)}
          onCompositionStart={compositionStart}
          onCompositionEnd={compositionEnd}
          onBlur={() => void flush()}
          className="w-full rounded-md border border-[var(--border)] bg-[var(--surface)] p-2 text-xs text-[var(--ink)] focus:outline-2 focus:outline-[var(--accent)]"
          placeholder="输入翻译文本（Ctrl+Enter 保存并跳下一个）..."
        />
      </div>

      <details className="rounded border border-[var(--border)] p-1.5">
        <summary className="cursor-pointer text-[var(--ink-muted)]">原文内容（点击查看/编辑）</summary>
        <textarea
          rows={2} disabled={disabled} value={draftSrc}
          onChange={(e) => updateSource(e.target.value)}
          onCompositionStart={compositionStart}
          onCompositionEnd={compositionEnd}
          onBlur={() => void flush()}
          className="mt-1.5 w-full rounded border border-[var(--border)] bg-[var(--surface)] p-1.5 text-xs"
        />
      </details>

      <div className="grid grid-cols-2 gap-2">
        <div className="space-y-1">
          <span className="text-[var(--ink-muted)]">排版方向</span>
          <div className="grid grid-cols-2 rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
            {([['vertical', '竖排'], ['horizontal', '横排']] as const).map(([m, label]) => (
              <button
                key={m} type="button" disabled={layoutDisabled}
                onClick={() => void patch({ writing_mode: m })}
                className={cn(
                  'rounded py-1 text-[11px] cursor-pointer disabled:opacity-50',
                  resolveEffectiveWritingMode(region, typesetPolicy) === m ? 'bg-[var(--accent)] text-white font-medium' : 'text-[var(--ink-secondary)]',
                )}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
        <div className="space-y-1">
          <span className="text-[var(--ink-muted)]">对齐方式</span>
          <div className="grid grid-cols-3 rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
            {([['start', AlignLeft, '靠前'], ['center', AlignCenter, '居中'], ['end', AlignRight, '靠后']] as const).map(([a, Icon, tip]) => (
              <button
                key={a} type="button" disabled={layoutDisabled} title={tip}
                onClick={() => void patch({ text_align: a })}
                className={cn(
                  'flex items-center justify-center rounded py-1 cursor-pointer disabled:opacity-50',
                  resolveEffectiveTextAlign(region, typesetPolicy) === a ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-secondary)]',
                )}
              >
                <Icon className="h-3.5 w-3.5" />
              </button>
            ))}
          </div>
        </div>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <div className="space-y-1">
          <span className="text-[var(--ink-muted)]">字体选择</span>
          <FontPicker value={region.font_family} fonts={fonts} disabled={disabled} onChange={(val) => patch({ font_family: val })} onNotify={onNotify} />
        </div>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">擦除模式</span>
          <Select className="h-8 text-xs" disabled={disabled} value={region.inpaint_mode} onChange={(e) => void patch({ inpaint_mode: e.target.value })}>
            <option value="lama">lama (LaMa)</option>
            <option value="auto">auto (自动快填)</option>
            <option value="solid_fill">solid_fill (纯色)</option>
            {region.inpaint_mode === 'custom' && <option value="custom">custom</option>}
          </Select>
        </label>
      </div>

      <RegionStyleFields draftStyle={draftStyle} disabled={disabled} onChange={updateStyle} onCommit={() => void flush()} />

      <RegionActionFooter
        region={region} disabled={disabled} busy={busy} anyLock={anyLock}
        syncableCount={syncableCount} hasHttpInpaint={hasHttpInpaint}
        onPatch={patch}
        onApplyStyleToPage={async (incFs) => { await flush(); await onApplyStyleToPage(region, incFs); }}
        onReInpaint={onReInpaint} onOcrRegion={onOcrRegion}
        onRetranslate={onRetranslate} onDeleteSelected={onDeleteSelected}
      />
    </div>
  );
}
