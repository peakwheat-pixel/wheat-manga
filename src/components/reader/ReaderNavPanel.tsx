import { useEffect, useMemo, useRef } from 'react';
import { Bookmark, BookOpen, Image as ImageIcon, ListTree, X } from 'lucide-react';
import { ReaderPageBrowser } from '@/components/reader/ReaderPageBrowser';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import type { ChapterSummary, IssueMarkerItem, PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

export type ReaderNavTab = 'toc' | 'pages';

interface ReaderNavPanelProps {
  pages: PageItem[];
  chapters: ChapterSummary[];
  pageIdx: number;
  bookmarks: number[];
  issues: IssueMarkerItem[];
  activeTab: ReaderNavTab;
  onChangeTab: (tab: ReaderNavTab) => void;
  onJumpToPage: (idx: number) => void;
  onClose: () => void;
}

export function ReaderNavPanel(props: ReaderNavPanelProps) {
  const { pages, chapters, pageIdx, bookmarks, issues, activeTab, onChangeTab, onJumpToPage, onClose } = props;
  const activeChapterBtnRef = useRef<HTMLButtonElement>(null);

  const activeChapterId = pages[pageIdx]?.chapter_id ?? null;
  const bookmarkSet = useMemo(() => new Set(bookmarks), [bookmarks]);
  const chapterMap = useMemo(() => new Map(chapters.map((c) => [c.id, c])), [chapters]);
  const openIssueCountByPage = useMemo(() => {
    const map = new Map<string, number>();
    for (const m of issues) {
      if (m.state === 'open') map.set(m.page_id, (map.get(m.page_id) ?? 0) + 1);
    }
    return map;
  }, [issues]);

  const chapterRanges = useMemo(() => {
    const ranges = new Map<string, { start: number; end: number }>();
    pages.forEach((p, idx) => {
      if (!p.chapter_id) return;
      const cur = ranges.get(p.chapter_id);
      if (cur) cur.end = idx;
      else ranges.set(p.chapter_id, { start: idx, end: idx });
    });
    return ranges;
  }, [pages]);

  useEffect(() => {
    if (activeTab === 'toc' && activeChapterId) {
      activeChapterBtnRef.current?.scrollIntoView?.({ block: 'nearest' });
    }
  }, [activeTab, activeChapterId]);

  return (
    <Card className="flex h-full w-64 shrink-0 flex-col overflow-hidden p-2">
      <div className="mb-2 flex items-center justify-between gap-1 border-b border-[var(--border)] pb-2">
        <div className="flex flex-1 items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5 text-xs">
          <button
            type="button"
            onClick={() => onChangeTab('toc')}
            className={cn(
              'flex flex-1 cursor-pointer items-center justify-center gap-1 rounded px-2 py-1 font-medium transition-colors',
              activeTab === 'toc' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
            )}
          >
            <ListTree className="h-3.5 w-3.5" />
            目录
          </button>
          <button
            type="button"
            onClick={() => onChangeTab('pages')}
            className={cn(
              'flex flex-1 cursor-pointer items-center justify-center gap-1 rounded px-2 py-1 font-medium transition-colors',
              activeTab === 'pages' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
            )}
          >
            <ImageIcon className="h-3.5 w-3.5" />
            页面 ({pages.length})
          </button>
        </div>
        <Button size="icon" variant="ghost" className="h-7 w-7 shrink-0" onClick={onClose} title="收起侧栏 (T)" aria-label="收起目录与页面栏">
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>

      {activeTab === 'toc' ? (
        <div className="flex flex-1 flex-col gap-3 overflow-y-auto pr-0.5">
          <div className="space-y-1">
            <div className="px-1 text-[11px] font-semibold text-[var(--ink-muted)]">
              章节目录（{chapters.length > 0 ? chapters.length : 1}）
            </div>
            {chapters.length > 0 ? (
              chapters.map((ch, idx) => {
                const range = chapterRanges.get(ch.id);
                const startIdx = range?.start ?? ch.first_page_index;
                const isActive = ch.id === activeChapterId;
                return (
                  <button
                    key={ch.id}
                    ref={isActive ? activeChapterBtnRef : undefined}
                    type="button"
                    disabled={startIdx == null}
                    onClick={() => startIdx != null && onJumpToPage(startIdx)}
                    className={cn(
                      'flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border px-2.5 py-2 text-left text-xs transition-colors disabled:cursor-not-allowed disabled:opacity-50',
                      isActive
                        ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]'
                        : 'border-transparent text-[var(--ink)] hover:bg-[var(--surface-muted)]',
                    )}
                  >
                    <span className="min-w-0 truncate font-medium" title={ch.title}>{idx + 1}. {ch.title}</span>
                    <span className="shrink-0 font-mono text-[10px] text-[var(--ink-muted)]">
                      {range ? `P${range.start + 1}-${range.end + 1}` : `${ch.page_count}页`}
                    </span>
                  </button>
                );
              })
            ) : (
              <button
                type="button"
                disabled={pages.length === 0}
                onClick={() => onJumpToPage(0)}
                className="flex w-full cursor-pointer items-center justify-between rounded-md border border-[var(--accent)] bg-[var(--accent-soft)] px-2.5 py-2 text-xs font-medium text-[var(--accent)] disabled:cursor-not-allowed disabled:opacity-50"
              >
                <span className="flex items-center gap-1.5"><BookOpen className="h-3.5 w-3.5" />全卷正文</span>
                <span className="font-mono text-[10px]">{pages.length} 页</span>
              </button>
            )}
          </div>

          {bookmarks.length > 0 && (
            <div className="space-y-1 border-t border-[var(--border)] pt-2">
              <div className="px-1 text-[11px] font-semibold text-[var(--ink-muted)]">书签（{bookmarks.length}）</div>
              {bookmarks.map((bIdx) => (
                <button
                  key={bIdx}
                  type="button"
                  onClick={() => onJumpToPage(bIdx)}
                  className={cn(
                    'flex w-full cursor-pointer items-center justify-between rounded-md px-2.5 py-1.5 text-left text-xs transition-colors',
                    bIdx === pageIdx ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]' : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)]',
                  )}
                >
                  <span className="flex items-center gap-1.5"><Bookmark className="h-3 w-3 text-amber-500" />第 {bIdx + 1} 页</span>
                  {pages[bIdx]?.chapter_id && chapterMap.get(pages[bIdx].chapter_id!) && (
                    <span className="max-w-24 truncate text-[10px] text-[var(--ink-muted)]">{chapterMap.get(pages[bIdx].chapter_id!)?.title}</span>
                  )}
                </button>
              ))}
            </div>
          )}
        </div>
      ) : (
        <ReaderPageBrowser
          pages={pages}
          chapters={chapters}
          pageIdx={pageIdx}
          bookmarkSet={bookmarkSet}
          chapterMap={chapterMap}
          openIssueCountByPage={openIssueCountByPage}
          onJumpToPage={onJumpToPage}
        />
      )}
    </Card>
  );
}
