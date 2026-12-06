import { useState } from 'react';
import { Image as ImageIcon, List, Lock } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { nmPageThumbUrl } from '@/lib/tauri';
import type { ChapterSummary, PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchPageListProps {
  pages: PageItem[];
  chapters: ChapterSummary[];
  activePageIdx: number;
  openIssueCountByPage: Map<string, number>;
  onSelectPage: (idx: number) => void;
  onRevealPageSource: (pageId: string) => void;
}

function statusDotClass(status: string): string {
  if (status === 'done') return 'bg-emerald-500';
  if (status === 'failed') return 'bg-rose-500';
  if (status === 'detected' || status === 'ocr_done' || status === 'translated' || status === 'inpainted') {
    return 'bg-amber-500';
  }
  return 'bg-slate-400';
}

export function WorkbenchPageList({
  pages,
  chapters,
  activePageIdx,
  openIssueCountByPage,
  onSelectPage,
  onRevealPageSource,
}: WorkbenchPageListProps) {
  const [listView, setListView] = useState<'thumb' | 'compact'>('thumb');
  const activePage = pages[activePageIdx];
  const chapterMap = new Map(chapters.map((c) => [c.id, c]));

  return (
    <Card className="flex flex-col overflow-hidden p-2">
      <div className="mb-2 flex items-center justify-between px-1">
        <span className="text-xs font-semibold text-[var(--ink-muted)]">页面（{pages.length}）</span>
        <div className="flex items-center rounded border border-[var(--border)] bg-[var(--bg)] p-0.5 text-[11px]">
          <button
            type="button"
            onClick={() => setListView('thumb')}
            title="缩略图视图"
            className={cn(
              'inline-flex items-center gap-0.5 rounded px-1.5 py-0.5 cursor-pointer',
              listView === 'thumb' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-muted)] hover:text-[var(--ink)]',
            )}
          >
            <ImageIcon className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={() => setListView('compact')}
            title="紧凑列表视图"
            className={cn(
              'inline-flex items-center gap-0.5 rounded px-1.5 py-0.5 cursor-pointer',
              listView === 'compact' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-muted)] hover:text-[var(--ink)]',
            )}
          >
            <List className="h-3 w-3" />
          </button>
        </div>
      </div>

      {chapters.length > 0 && (
        <Select
          className="mb-2 h-7 text-xs"
          value={activePage?.chapter_id ?? ''}
          onChange={(e) => {
            const ch = chapters.find((c) => c.id === e.target.value);
            if (ch && ch.first_page_index != null) onSelectPage(ch.first_page_index);
          }}
          aria-label="按章节跳转"
        >
          <option value="">跳转章节（{chapters.length}）...</option>
          {chapters.map((ch) => (
            <option key={ch.id} value={ch.id} disabled={ch.first_page_index == null}>
              {ch.title} ({ch.page_count}页)
            </option>
          ))}
        </Select>
      )}

      <div className="flex-1 space-y-1.5 overflow-y-auto pr-0.5">
        {pages.map((p, idx) => {
          const openIssues = openIssueCountByPage.get(p.id) ?? 0;
          const prevChapterId = idx > 0 ? pages[idx - 1].chapter_id : null;
          const showGroupHeader = chapters.length > 0 && p.chapter_id && p.chapter_id !== prevChapterId;
          const chTitle = p.chapter_id ? chapterMap.get(p.chapter_id)?.title : null;
          const isActive = idx === activePageIdx;

          return (
            <div key={p.id}>
              {showGroupHeader && chTitle && (
                <div className="mt-1.5 mb-1 truncate border-t border-[var(--border)] px-1.5 pt-1.5 text-[11px] font-semibold text-[var(--ink-muted)]" title={chTitle}>
                  {chTitle}
                </div>
              )}

              {listView === 'compact' ? (
                <button
                  type="button"
                  onClick={() => onSelectPage(idx)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    onRevealPageSource(p.id);
                  }}
                  title="左键切页；右键打开原图所在文件夹"
                  className={cn(
                    'flex w-full items-center justify-between gap-1 rounded-lg px-2 py-1.5 text-left text-xs cursor-pointer',
                    isActive ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'hover:bg-[var(--surface-muted)]',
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
              ) : (
                <button
                  type="button"
                  onClick={() => onSelectPage(idx)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    onRevealPageSource(p.id);
                  }}
                  title={`第 ${p.page_index + 1} 页（${p.status}）· 右键定位原图`}
                  className={cn(
                    'group relative block w-full overflow-hidden rounded-lg border p-1 text-left cursor-pointer transition-colors',
                    isActive
                      ? 'border-[var(--accent)] bg-[var(--accent-soft)] ring-2 ring-[var(--accent)]/40'
                      : 'border-[var(--border)] bg-[var(--bg)] hover:border-[var(--accent)]/60',
                  )}
                >
                  <div className="relative h-32 w-full overflow-hidden rounded bg-slate-900/10">
                    <img
                      src={nmPageThumbUrl(p.id)}
                      alt={`第 ${p.page_index + 1} 页`}
                      loading="lazy"
                      decoding="async"
                      draggable={false}
                      className="h-full w-full object-contain"
                    />
                    <span className="absolute left-1 top-1 inline-flex items-center gap-1 rounded bg-slate-950/75 px-1.5 py-0.5 text-[10px] font-medium text-white">
                      <span className={cn('h-1.5 w-1.5 rounded-full', statusDotClass(p.status))} />
                      P{p.page_index + 1}
                    </span>
                    {p.page_locked && (
                      <span className="absolute right-1 top-1 rounded bg-amber-500/90 p-0.5 text-white" title="整页锁定">
                        <Lock className="h-2.5 w-2.5" />
                      </span>
                    )}
                    {openIssues > 0 && (
                      <span className="absolute bottom-1 right-1 rounded-full bg-rose-600 px-1.5 py-0.5 text-[10px] font-bold text-white shadow">
                        {openIssues}
                      </span>
                    )}
                  </div>
                </button>
              )}
            </div>
          );
        })}
      </div>
    </Card>
  );
}
