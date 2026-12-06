import { Lock } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Card } from '@/components/ui/Card';
import type { PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchPageListProps {
  pages: PageItem[];
  activePageIdx: number;
  openIssueCountByPage: Map<string, number>;
  onSelectPage: (idx: number) => void;
  onRevealPageSource: (pageId: string) => void;
}

export function WorkbenchPageList({
  pages,
  activePageIdx,
  openIssueCountByPage,
  onSelectPage,
  onRevealPageSource,
}: WorkbenchPageListProps) {
  return (
    <Card className="overflow-y-auto p-2">
      <div className="mb-2 px-2 text-xs font-semibold text-[var(--ink-muted)]">页面（{pages.length}）</div>
      <div className="space-y-1">
        {pages.map((p, idx) => {
          const openIssues = openIssueCountByPage.get(p.id) ?? 0;
          return (
            <button
              key={p.id}
              type="button"
              onClick={() => onSelectPage(idx)}
              onContextMenu={(e) => {
                e.preventDefault();
                onRevealPageSource(p.id);
              }}
              title="左键切页；右键打开原图所在文件夹"
              className={cn(
                'flex w-full items-center justify-between gap-1 rounded-lg px-2 py-1.5 text-left text-xs cursor-pointer',
                idx === activePageIdx ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'hover:bg-[var(--surface-muted)]',
              )}
            >
              <span className="flex items-center gap-1 truncate">
                {p.page_locked && <Lock className="h-3 w-3 shrink-0 text-amber-600" />}
                第 {p.page_index + 1} 页
              </span>
              <div className="flex items-center gap-1">
                {openIssues > 0 && <Badge tone="danger">{openIssues}</Badge>}
                <Badge tone={p.status === 'done' ? 'success' : p.status === 'failed' ? 'danger' : 'neutral'}>{p.status}</Badge>
              </div>
            </button>
          );
        })}
      </div>
    </Card>
  );
}
