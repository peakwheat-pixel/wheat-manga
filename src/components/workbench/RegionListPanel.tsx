import { Eraser, Languages, Lock, Merge, ScanText, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { selectionHasLockedRegion } from '@/components/workbench/regionLockCheck';
import { DEFAULT_TYPESET_POLICY, resolveEffectiveTextColor, type TypesetPolicy } from '@/lib/typesetPolicy';
import type { RegionItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface RegionListPanelProps {
  regions: RegionItem[];
  selectedIds: string[];
  pageLocked: boolean;
  busyRegionId: string | null;
  typesetPolicy?: TypesetPolicy;
  onSelectRegions: (ids: string[]) => void;
  onMergeSelected: () => void;
  onDeleteSelected: () => void;
  onReInpaint: (regionId: string) => void;
  onOcrRegion: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
}

export function RegionListPanel({
  regions,
  selectedIds,
  pageLocked,
  busyRegionId,
  typesetPolicy = DEFAULT_TYPESET_POLICY,
  onSelectRegions,
  onMergeSelected,
  onDeleteSelected,
  onReInpaint,
  onOcrRegion,
  onRetranslate,
}: RegionListPanelProps) {
  // 所选里含加锁框：合并 / 删除按钮与键盘路径一样前置禁用
  const selectionLocked = selectionHasLockedRegion(regions, selectedIds);

  if (regions.length === 0) {
    return (
      <div className="flex h-full items-center justify-center p-4 text-center text-xs text-[var(--ink-muted)]">
        当前页暂无检测区域。点击「运行当前页」或使用工具栏「划框新建」手动添加气泡。
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {selectedIds.length >= 2 && (
        <div className="flex items-center justify-between border-b border-[var(--border)] bg-amber-50 px-3 py-1.5 text-xs text-amber-900">
          <span>已多选 {selectedIds.length} 项</span>
          <div className="flex gap-1">
            <Button size="sm" variant="primary" disabled={pageLocked || selectionLocked} onClick={onMergeSelected}>
              <Merge className="h-3 w-3" />
              合并
            </Button>
            <Button size="sm" variant="danger" disabled={pageLocked || selectionLocked} onClick={onDeleteSelected}>
              <Trash2 className="h-3 w-3" />
            </Button>
          </div>
        </div>
      )}

      <div className="flex-1 space-y-2 overflow-y-auto p-3">
        {regions.map((r, idx) => {
          const busy = busyRegionId === r.id;
          const selected = selectedIds.includes(r.id);
          return (
            <div
              key={r.id}
              onClick={(e) => {
                if (e.shiftKey || e.ctrlKey) {
                  const next = selected ? selectedIds.filter((id) => id !== r.id) : [...selectedIds, r.id];
                  onSelectRegions(next);
                } else {
                  onSelectRegions([r.id]);
                }
              }}
              className={cn(
                'cursor-pointer rounded-lg border p-2.5 text-xs transition-colors',
                selected
                  ? 'border-amber-500 bg-amber-50/40'
                  : 'border-[var(--border)] bg-[var(--bg)] hover:bg-[var(--surface-muted)]',
              )}
            >
              <div className="flex flex-wrap items-center justify-between gap-1">
                <div className="flex items-center gap-1.5">
                  <span className="font-mono font-bold text-[var(--accent)]">#{idx + 1}</span>
                  <Badge tone={r.in_bubble ? 'accent' : 'amber'}>{r.in_bubble ? '气泡内' : '跨画面'}</Badge>
                  {r.is_sfx && <Badge tone="neutral">拟声词</Badge>}
                  <span className="inline-block h-3 w-3 rounded-full border border-slate-300" style={{ backgroundColor: resolveEffectiveTextColor(r, typesetPolicy) }} />
                </div>
                <div className="flex items-center gap-1">
                  {r.translation_locked && <Badge tone="success"><Lock className="h-2.5 w-2.5" />译</Badge>}
                  {r.inpaint_locked && <Badge tone="success"><Lock className="h-2.5 w-2.5" />擦</Badge>}
                  {r.region_locked && <Badge tone="success"><Lock className="h-2.5 w-2.5" />框</Badge>}
                </div>
              </div>

              <div className="mt-1.5 space-y-1">
                <div className="line-clamp-2 text-[var(--ink-muted)]">
                  原文：{r.source_text || <span className="italic">（空）</span>}
                </div>
                <div className="line-clamp-2 font-medium text-[var(--ink)]">
                  译文：{r.translated_text || <span className="italic text-[var(--ink-muted)]">（待翻译）</span>}
                </div>
              </div>

              <div className="mt-2 flex flex-wrap gap-1.5 border-t border-[var(--border)] pt-2" onClick={(e) => e.stopPropagation()}>
                <Button size="sm" variant="outline" disabled={pageLocked || busy || r.inpaint_locked} onClick={() => onReInpaint(r.id)}>
                  <Eraser className="h-3 w-3" />
                  重擦
                </Button>
                <Button size="sm" variant="outline" disabled={pageLocked || busy || r.region_locked} onClick={() => onOcrRegion(r.id)}>
                  <ScanText className="h-3 w-3" />
                  单框识别 (OCR)
                </Button>
                <Button size="sm" variant="outline" disabled={pageLocked || busy || r.translation_locked} onClick={() => onRetranslate(r.id)}>
                  <Languages className="h-3 w-3" />
                  重译
                </Button>
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
