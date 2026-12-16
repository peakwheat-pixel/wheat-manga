import { useEffect, useMemo, useRef, useState } from 'react';
import { Image as ImageIcon, List, Lock } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import {
  PageListContextMenu,
  type PageContextMenuPayload,
  type PageListContextMenuHandle,
} from '@/components/workbench/PageListContextMenu';
import { useVirtualList } from '@/components/workbench/useVirtualList';
import { nmPageThumbUrl } from '@/lib/tauri';
import type { ChapterSummary, PageItem, PipelineMode } from '@/lib/types';
import { cn } from '@/lib/utils';

type PageFilter = 'all' | 'failed' | 'issues';

interface WorkbenchPageListProps {
  pages: PageItem[];
  chapters: ChapterSummary[];
  activePageIdx: number;
  running: boolean;
  openIssueCountByPage: Map<string, number>;
  onSelectPage: (idx: number) => void;
  onRunPageMode: (page: PageItem, mode: PipelineMode) => void;
  onTogglePageLock: (page: PageItem) => void;
  onExportPagePng: (page: PageItem) => void;
  onRevealPageSource: (pageId: string) => void;
}

function pageLabel(page: PageItem) {
  return page.status === 'inpainted' && page.translate_status === 'pending' ? '已擦除，待翻译' : page.status;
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
  pages, chapters, activePageIdx, running, openIssueCountByPage,
  onSelectPage, onRunPageMode, onTogglePageLock, onExportPagePng, onRevealPageSource,
}: WorkbenchPageListProps) {
  const [listView, setListView] = useState<'thumb' | 'compact'>('thumb');
  const [filter, setFilter] = useState<PageFilter>('all');
  const listRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<PageListContextMenuHandle>(null);
  const [menuPayload, setMenuPayload] = useState<PageContextMenuPayload | null>(null);
  const activePage = pages[activePageIdx];
  const chapterMap = useMemo(() => new Map(chapters.map((c) => [c.id, c])), [chapters]);

  const failedCount = useMemo(() => pages.filter((p) => p.status === 'failed').length, [pages]);
  const issuePagesCount = useMemo(
    () => pages.filter((p) => (openIssueCountByPage.get(p.id) ?? 0) > 0).length,
    [pages, openIssueCountByPage],
  );

  const visibleEntries = useMemo(
    () =>
      pages
        .map((page, idx) => ({ page, idx }))
        .filter(({ page }) => {
          if (filter === 'failed') return page.status === 'failed';
          if (filter === 'issues') return (openIssueCountByPage.get(page.id) ?? 0) > 0;
          return true;
        })
        .map((entry, vIdx, arr) => {
          const prevChId = vIdx > 0 ? arr[vIdx - 1].page.chapter_id : null;
          const showGroupHeader = chapters.length > 1 && !!entry.page.chapter_id && entry.page.chapter_id !== prevChId;
          const chTitle = showGroupHeader && entry.page.chapter_id ? chapterMap.get(entry.page.chapter_id)?.title ?? null : null;
          return { ...entry, showGroupHeader: showGroupHeader && !!chTitle, chTitle };
        }),
    [pages, filter, openIssueCountByPage, chapters.length, chapterMap],
  );

  const itemHeights = useMemo(
    () =>
      visibleEntries.map((e) => (listView === 'thumb' ? 142 : 36) + (e.showGroupHeader ? 32 : 0)),
    [visibleEntries, listView],
  );
  const virtual = useVirtualList(itemHeights, listRef);

  useEffect(() => {
    const vIdx = visibleEntries.findIndex((e) => e.idx === activePageIdx);
    if (vIdx >= 0) virtual.scrollToIndex(vIdx);
  }, [activePageIdx, listView, visibleEntries, virtual.scrollToIndex]);

  const openContext = (ev: React.MouseEvent, page: PageItem) => {
    ev.preventDefault();
    const p = { clientX: ev.clientX, clientY: ev.clientY, page };
    setMenuPayload(p);
    menuRef.current?.openAt(p);
  };

  return (
    <Card className="flex flex-col overflow-hidden p-2">
      <div className="mb-1.5 flex items-center justify-between px-1">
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

      <div className="mb-1.5 flex items-center gap-1 text-[11px]">
        {([
          ['all', `全部`],
          ['failed', `失败 ${failedCount}`],
          ['issues', `问题 ${issuePagesCount}`],
        ] as const).map(([key, label]) => (
          <button
            key={key}
            type="button"
            onClick={() => setFilter(key)}
            className={cn(
              'flex-1 rounded px-1.5 py-0.5 whitespace-nowrap cursor-pointer',
              filter === key
                ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]'
                : 'text-[var(--ink-muted)] hover:bg-[var(--surface-muted)]',
            )}
          >
            {label}
          </button>
        ))}
      </div>

      {chapters.length > 1 && (
        <Select
          className="mb-1.5 h-7 text-xs"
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

      <div ref={listRef} className="flex-1 overflow-y-auto pr-0.5">
        {visibleEntries.length === 0 ? (
          <div className="py-6 text-center text-[11px] text-[var(--ink-muted)]">当前筛选无页面</div>
        ) : (
          <div className="space-y-1.5" style={{ paddingTop: virtual.padTop, paddingBottom: virtual.padBottom }}>
            {visibleEntries.slice(virtual.start, virtual.end).map(({ page: p, idx, showGroupHeader, chTitle }) => {
              const openIssues = openIssueCountByPage.get(p.id) ?? 0;
              const isActive = idx === activePageIdx;

              return (
                <div key={p.id} data-wb-page-idx={idx}>
                  {showGroupHeader && chTitle && (
                    <div className="mt-1.5 mb-1 truncate border-t border-[var(--border)] px-1.5 pt-1.5 text-[11px] font-semibold text-[var(--ink-muted)]" title={chTitle}>
                      {chTitle}
                    </div>
                  )}

                  {listView === 'compact' ? (
                    <button
                      type="button"
                      onClick={() => onSelectPage(idx)}
                      onContextMenu={(e) => openContext(e, p)}
                      title="左键切页；右键打开单页操作菜单"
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
                        <Badge tone={p.status === 'done' ? 'success' : p.status === 'failed' ? 'danger' : 'neutral'}>{pageLabel(p)}</Badge>
                      </div>
                    </button>
                  ) : (
                    <button
                      type="button"
                      onClick={() => onSelectPage(idx)}
                      onContextMenu={(e) => openContext(e, p)}
                      title={`第 ${p.page_index + 1} 页（${pageLabel(p)}）· 右键打开单页菜单`}
                      className={cn(
                        'group relative block w-full overflow-hidden rounded-lg border p-1 text-left cursor-pointer transition-colors',
                        isActive
                          ? 'border-[var(--accent)] bg-[var(--accent-soft)] ring-2 ring-[var(--accent)]/40'
                          : 'border-[var(--border)] bg-[var(--bg)] hover:border-[var(--accent)]/60',
                      )}
                    >
                      <div className="relative h-32 w-full overflow-hidden rounded bg-slate-900/10">
                        <img
                          src={nmPageThumbUrl(p.id, p.updated_at)}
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
        )}
      </div>

      <PageListContextMenu
        ref={menuRef}
        payload={menuPayload}
        running={running}
        onClose={() => setMenuPayload(null)}
        onRunPageMode={onRunPageMode}
        onTogglePageLock={onTogglePageLock}
        onExportPagePng={onExportPagePng}
        onRevealPageSource={onRevealPageSource}
      />
    </Card>
  );
}
