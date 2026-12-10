import { CopyCheck, Eraser, Languages, ScanText, Sparkles, Trash2 } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import type { RegionItem } from '@/lib/types';

interface RegionActionFooterProps {
  region: RegionItem;
  disabled: boolean;
  busy: boolean;
  anyLock: boolean;
  syncableCount: number;
  hasHttpInpaint: boolean;
  onPatch: (fields: Partial<RegionItem>) => Promise<void>;
  onApplyStyleToPage: (includeFontSize: boolean) => Promise<void>;
  onReInpaint: (regionId: string, engine?: 'lama' | 'http_plugin') => void;
  onOcrRegion?: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
  onDeleteSelected: () => void;
}

export function RegionActionFooter({
  region, disabled, busy, anyLock, syncableCount, hasHttpInpaint,
  onPatch, onApplyStyleToPage, onReInpaint, onOcrRegion, onRetranslate, onDeleteSelected,
}: RegionActionFooterProps) {
  return (
    <div className="space-y-2.5 border-t border-[var(--border)] pt-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-3 text-[var(--ink-secondary)]">
          <label className="inline-flex items-center gap-1 cursor-pointer">
            <input type="checkbox" disabled={disabled} checked={region.in_bubble} onChange={(e) => void onPatch({ in_bubble: e.target.checked })} />
            气泡内
          </label>
          <label className="inline-flex items-center gap-1 cursor-pointer">
            <input type="checkbox" disabled={disabled} checked={region.is_sfx} onChange={(e) => void onPatch({ is_sfx: e.target.checked })} />
            拟声词
          </label>
        </div>

        <div className="flex flex-wrap gap-1">
          <Button
            size="sm"
            variant="outline"
            className="h-7 px-2 text-[11px]"
            disabled={disabled || syncableCount === 0}
            onClick={() => void onApplyStyleToPage(false)}
            title="将字体、排版方向、对齐、行高、字距、字色与描边同步到本页未锁定气泡，保留各自字号/自动字号"
          >
            <CopyCheck className="h-3 w-3" />
            同步字体样式
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2 text-[11px]"
            disabled={disabled || syncableCount === 0}
            onClick={() => void onApplyStyleToPage(true)}
            title="连同当前固定字号一并同步到本页所有未锁定气泡"
          >
            含字号全同步
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap gap-1.5 border-t border-[var(--border)] pt-2">
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={disabled || busy || region.inpaint_locked} onClick={() => onReInpaint(region.id, 'lama')}>
          <Eraser className="h-3 w-3" />
          强制 LaMa
        </Button>
        {hasHttpInpaint && (
          <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={disabled || busy || region.inpaint_locked} onClick={() => onReInpaint(region.id, 'http_plugin')}>
            <Sparkles className="h-3 w-3" />
            AI重绘
          </Button>
        )}
        {onOcrRegion && (
          <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={disabled || busy || region.region_locked} onClick={() => onOcrRegion(region.id)}>
            <ScanText className="h-3 w-3" />
            识别(OCR)
          </Button>
        )}
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={disabled || busy || region.translation_locked} onClick={() => onRetranslate(region.id)}>
          <Languages className="h-3 w-3" />
          重译
        </Button>
        <Button size="sm" variant="danger" className="h-7 px-2 text-[11px]" disabled={disabled || anyLock} onClick={onDeleteSelected}>
          <Trash2 className="h-3 w-3" />
          删除
        </Button>
      </div>
    </div>
  );
}
