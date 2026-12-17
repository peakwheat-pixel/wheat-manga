import { useEffect, useMemo, useRef, useState } from 'react';
import { Bookmark, Image as ImageIcon, List } from 'lucide-react';
import { useVirtualList } from '@/components/workbench/useVirtualList';
import { Input } from '@/components/ui/Input';
import { nmPageThumbUrl } from '@/lib/tauri';
import type { ChapterSummary, PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface ReaderPageBrowserProps {
  pages: PageItem[];
  chapters: ChapterSummary[];
  pageIdx: number;
  bookmarkSet: Set<number>;
  chapterMap: Map<string, ChapterSummary>;
  openIssueCountByPage: Map<string, number>;
  onJumpToPage: (idx: number) => void;
}

/**
 * 独立挂载的虚拟滚动页面浏览子组件：
 * 仅在切换到「页面」标签时挂载，保证 useVirtualList 初始化时 listRef 已就绪并正确绑定 scroll 与 ResizeObserver。
 */
export function ReaderPageBrowser(props: ReaderPageBrowserProps) {
  const { pages, chapters, pageIdx, bookmarkSet, chapterMap, openIssueCountByPage, onJumpToPage } = props;
  const [listView, setListView] = useState<'thumb' | 'compact'>('thumb');
  const [jumpInput, setJumpInput] = useState('');
  const listRef = useRef<HTMLDivElement>(null);

  const pageEntries = useMemo(
    () =>
      pages.map((page, idx) => {
        const prevChId = idx > 0 ? pages[idx - 1].chapter_id : null;
        const showHeader = chapters.length > 1 && !!page.chapter_id && page.chapter_id !== prevChId;
        const chTitle = showHeader && page.chapter_id ? chapterMap.get(page.chapter_id)?.title ?? null : null;
        return { page, idx, showHeader: showHeader && !!chTitle, chTitle };
      }),
    [pages, chapters.length, chapterMap],
  );

  const itemHeights = useMemo(
    () => pageEntries.map((e) => (listView === 'thumb' ? 136 : 36) + (e.showHeader ? 28 : 0)),
    [pageEntries, listView],
  );
  const virtual = useVirtualList(itemHeights, listRef);

  useEffect(() => {
    if (pageEntries.length > 0) virtual.scrollToIndex(pageIdx);
  }, [pageIdx, listView, pageEntries.length, virtual.scrollToIndex]);

  const submitJump = () => {
    const num = Number.parseInt(jumpInput.trim(), 10);
    if (!Number.isFinite(num) || pages.length === 0) return;
    onJumpToPage(Math.min(Math.max(num - 1, 0), pages.length - 1));
    setJumpInput('');
  };

  return (
    <div className="flex flex-1 flex-col overflow-hidden">
      <div className="mb-2 flex items-center gap-1.5">
        <Input
          className="h-7 flex-1 text-xs"
          type="number"
          min={1}
          max={Math.max(1, pages.length)}
          disabled={pages.length === 0}
          value={jumpInput}
          placeholder={pages.length > 0 ? `跳页 (1-${pages.length})` : '暂无页面'}
          aria-label="快速跳转页码"
          onChange={(e) => setJumpInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault();
              submitJump();
            }
          }}
        />
        <div className="flex items-center rounded border border-[var(--border)] bg-[var(--bg)] p-0.5">
          <button
            type="button"
            onClick={() => setListView('thumb')}
            title="缩略图浏览"
            aria-label="缩略图浏览"
            className={cn('cursor-pointer rounded p-1', listView === 'thumb' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-muted)] hover:text-[var(--ink)]')}
          >
            <ImageIcon className="h-3 w-3" />
          </button>
          <button
            type="button"
            onClick={() => setListView('compact')}
            title="紧凑列表浏览"
            aria-label="紧凑列表浏览"
            className={cn('cursor-pointer rounded p-1', listView === 'compact' ? 'bg-[var(--accent)] text-white' : 'text-[var(--ink-muted)] hover:text-[var(--ink)]')}
          >
            <List className="h-3 w-3" />
          </button>
        </div>
      </div>

      <div ref={listRef} data-testid="reader-page-browser-list" className="flex-1 overflow-y-auto pr-0.5">
        {pageEntries.length === 0 ? (
          <div className="py-6 text-center text-xs text-[var(--ink-muted)]">暂无可浏览页面</div>
        ) : (
          <div className="space-y-1.5" style={{ paddingTop: virtual.padTop, paddingBottom: virtual.padBottom }}>
            {pageEntries.slice(virtual.start, virtual.end).map(({ page, idx, showHeader, chTitle }) => {
              const isActive = idx === pageIdx;
              const isBookmarked = bookmarkSet.has(idx);
              const issueCnt = openIssueCountByPage.get(page.id) ?? 0;
              return (
                <div key={page.id}>
                  {showHeader && (
                    <div className="mb-1 truncate px-1 pt-0.5 text-[10px] font-semibold text-[var(--ink-muted)]" title={chTitle ?? ''}>
                      {chTitle}
                    </div>
                  )}
                  <button
                    type="button"
                    onClick={() => onJumpToPage(idx)}
                    className={cn(
                      'w-full cursor-pointer rounded-md border text-left transition-colors',
                      isActive ? 'border-[var(--accent)] bg-[var(--accent-soft)]' : 'border-[var(--border)] bg-[var(--surface)] hover:bg-[var(--surface-muted)]',
                      listView === 'thumb' ? 'overflow-hidden p-1.5' : 'flex items-center justify-between px-2.5 py-1.5 text-xs',
                    )}
                  >
                    {listView === 'thumb' ? (
                      <div className="relative flex h-28 items-center justify-center overflow-hidden rounded bg-slate-900/10">
                        <img src={nmPageThumbUrl(page.id, page.updated_at)} alt={`第 ${idx + 1} 页`} loading="lazy" decoding="async" draggable={false} className="h-full w-full object-contain" />
                        <span className="absolute top-1 left-1 rounded bg-slate-900/75 px-1.5 py-0.5 font-mono text-[10px] text-white">P{idx + 1}</span>
                        <span className="absolute top-1 right-1 flex items-center gap-1">
                          {isBookmarked && <Bookmark className="h-3.5 w-3.5 fill-amber-400 text-amber-400 drop-shadow" />}
                          {issueCnt > 0 && <span className="rounded bg-rose-600 px-1 text-[10px] font-medium text-white">{issueCnt}</span>}
                        </span>
                      </div>
                    ) : (
                      <>
                        <span className={cn('font-mono', isActive ? 'font-semibold text-[var(--accent)]' : 'text-[var(--ink)]')}>第 {idx + 1} 页</span>
                        <span className="flex items-center gap-1.5 text-[10px] text-[var(--ink-muted)]">
                          {isBookmarked && <Bookmark className="h-3 w-3 fill-amber-400 text-amber-400" />}
                          {issueCnt > 0 && <span className="rounded bg-rose-100 px-1 text-rose-700">问题 {issueCnt}</span>}
                        </span>
                      </>
                    )}
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
