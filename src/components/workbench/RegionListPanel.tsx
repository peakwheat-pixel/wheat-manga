import { Eraser, Languages, Lock } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import type { RegionItem } from '@/lib/types';

interface RegionListPanelProps {
  regions: RegionItem[];
  busyRegionId: string | null;
  onReInpaint: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
}

export function RegionListPanel({
  regions,
  busyRegionId,
  onReInpaint,
  onRetranslate,
}: RegionListPanelProps) {
  if (regions.length === 0) {
    return (
      <div className="flex h-full items-center justify-center p-4 text-center text-xs text-[var(--ink-muted)]">
        当前页暂无检测区域。点击上方「运行当前页」或「整卷批翻」即可执行检测、OCR、采样、翻译与动态 LaMa 擦除。
      </div>
    );
  }

  return (
    <div className="space-y-2.5 overflow-y-auto p-3">
      {regions.map((r, idx) => {
        const busy = busyRegionId === r.id;
        return (
          <div
            key={r.id}
            className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2.5 text-xs"
          >
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <div className="flex items-center gap-1.5">
                <span className="font-mono font-bold text-[var(--accent)]">#{idx + 1}</span>
                <Badge tone={r.in_bubble ? 'accent' : 'amber'}>
                  {r.in_bubble ? '气泡内' : '跨画面'}
                </Badge>
                {r.is_sfx && <Badge tone="neutral">拟声词</Badge>}
                <span
                  className="inline-block h-3 w-3 rounded-full border border-slate-300"
                  style={{ backgroundColor: r.text_color }}
                  title={`采样字色 ${r.text_color}`}
                />
                {r.bg_color && (
                  <span
                    className="inline-block h-3 w-3 rounded-full border border-slate-300"
                    style={{ backgroundColor: r.bg_color }}
                    title={`采样底色 ${r.bg_color}`}
                  />
                )}
              </div>
              <div className="flex items-center gap-1">
                {r.translation_locked && (
                  <Badge tone="success">
                    <Lock className="h-2.5 w-2.5" />
                    译锁
                  </Badge>
                )}
                {r.inpaint_locked && (
                  <Badge tone="success">
                    <Lock className="h-2.5 w-2.5" />
                    擦锁
                  </Badge>
                )}
              </div>
            </div>

            <div className="mt-2 space-y-1">
              <div className="text-[var(--ink-muted)]">
                原文：{r.source_text || <span className="italic">（空）</span>}
              </div>
              <div className="font-medium text-[var(--ink)]">
                译文：{r.translated_text || <span className="italic text-[var(--ink-muted)]">（待翻译）</span>}
              </div>
            </div>

            <div className="mt-2 flex gap-1.5 border-t border-[var(--border)] pt-2">
              <Button
                size="sm"
                variant="outline"
                disabled={busy || r.inpaint_locked}
                onClick={() => onReInpaint(r.id)}
              >
                <Eraser className="h-3 w-3" />
                强制重擦
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={busy || r.translation_locked}
                onClick={() => onRetranslate(r.id)}
              >
                <Languages className="h-3 w-3" />
                重译
              </Button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
