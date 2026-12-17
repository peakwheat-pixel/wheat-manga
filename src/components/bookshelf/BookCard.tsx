import { useState } from 'react';
import { BookOpen, CheckSquare, FolderOpen, Layers, Pencil, Sparkles, Square, Trash2 } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { nmBookCoverUrl } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';
import { cn } from '@/lib/utils';

interface BookCardProps {
  book: BookSummary;
  index: number;
  batchMode: boolean;
  checked: boolean;
  onToggleChecked: (bookId: string) => void;
  onOpenDetail: (book: BookSummary) => void;
  onOpenWorkbench: (bookId: string) => void;
  onOpenReader: (bookId: string) => void;
  onEditBook: (book: BookSummary) => void;
  onRequestDelete: (book: BookSummary) => void;
}

const SOURCE_LABELS: Record<BookSummary['source_type'], string> = {
  folder: '文件夹',
  zip: 'ZIP',
  cbz: 'CBZ',
  pdf: 'PDF',
  images: '散图集',
  collection: '多章节',
  quick: '快速区',
};

const MAX_VISIBLE_TAGS = 3;

export function BookCard({
  book,
  index,
  batchMode,
  checked,
  onToggleChecked,
  onOpenDetail,
  onOpenWorkbench,
  onOpenReader,
  onEditBook,
  onRequestDelete,
}: BookCardProps) {
  const coverSrc = book.cover_page_id ? nmBookCoverUrl(book.id) : null;
  // 加载失败按封面地址记录：地址一变（封面更新）就自动回到正常显示
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const coverFailed = coverSrc !== null && failedSrc === coverSrc;
  const totalPages = Math.max(0, book.page_count);
  const donePages = Math.max(0, Math.min(book.done_count, totalPages));
  const progressPct =
    totalPages > 0
      ? donePages >= totalPages
        ? 100
        : Math.min(99, Math.round((donePages / totalPages) * 100))
      : 0;
  const isCompleted = totalPages > 0 && donePages >= totalPages && book.failed_count === 0;
  const displayTitle = book.chinese_title || book.title;
  const subtitleTooltip = book.description ? `${book.description}\n${book.source_path}` : book.source_path;
  const coverTitle = batchMode
    ? '点击勾选/取消'
    : book.failed_count > 0
      ? `点击查看书籍详情与章节（失败 ${book.failed_count} 页）`
      : '点击查看书籍详情与章节';
  const hiddenTags = book.tags.slice(MAX_VISIBLE_TAGS);

  return (
    <Card
      className={cn(
        'flex min-w-0 flex-col overflow-hidden transition-shadow hover:shadow-md',
        checked && 'ring-2 ring-[var(--accent)]',
        index >= 18 && 'shelf-card-deferred',
      )}
    >
      <div
        onClick={() => (batchMode ? onToggleChecked(book.id) : onOpenDetail(book))}
        className="relative aspect-[3/4] w-full cursor-pointer overflow-hidden bg-[var(--surface-muted)]"
        title={coverTitle}
      >
        {coverSrc && !coverFailed ? (
          <img
            src={coverSrc}
            alt={book.title}
            loading={index < 12 ? 'eager' : 'lazy'}
            decoding="async"
            onError={() => setFailedSrc(coverSrc)}
            className="h-full w-full object-cover"
          />
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-1.5 px-3 text-center text-[11px] text-[var(--ink-muted)]">
            <Layers className="h-6 w-6 opacity-60" />
            <span>{coverSrc ? '封面加载失败' : '暂无页面'}</span>
          </div>
        )}

        {/* 顶部单行左右分栏：杜绝来源标签与勾选框/失败角标碰撞重叠 */}
        <div className="pointer-events-none absolute inset-x-1.5 top-1.5 flex items-start justify-between gap-1">
          <span className="max-w-[60%] truncate rounded bg-slate-900/72 px-1.5 py-0.5 text-[10px] font-medium leading-tight text-white backdrop-blur-[2px]">
            {SOURCE_LABELS[book.source_type]}
          </span>

          {batchMode ? (
            <span className="shrink-0 rounded bg-[var(--surface)]/95 p-0.5 shadow-sm">
              {checked ? (
                <CheckSquare className="h-4 w-4 text-[var(--accent)]" />
              ) : (
                <Square className="h-4 w-4 text-[var(--ink-muted)]" />
              )}
            </span>
          ) : book.failed_count > 0 ? (
            <span className="max-w-[55%] shrink-0 truncate rounded bg-red-600/90 px-1.5 py-0.5 text-[10px] font-medium leading-tight text-white tabular-nums shadow-xs">
              失败 {book.failed_count}
            </span>
          ) : null}
        </div>

        {/* 底部轻渐变元数据条：页数与章数独立分层展示，避免遮挡封面上部 */}
        {(totalPages > 0 || book.chapter_count > 0) && (
          <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center justify-between gap-1.5 bg-gradient-to-t from-black/75 via-black/35 to-transparent px-2 pt-5 pb-1.5 text-[10px] font-medium leading-none text-white/95 tabular-nums">
            <span className="truncate">{totalPages} 页</span>
            {book.chapter_count > 0 && <span className="shrink-0">{book.chapter_count} 章</span>}
          </div>
        )}
      </div>

      <div className="flex min-w-0 flex-1 flex-col gap-1.5 p-2.5">
        <div onClick={() => onOpenDetail(book)} className="min-w-0 cursor-pointer">
          <h3
            className="truncate text-[13px] font-semibold leading-snug text-[var(--ink)] hover:text-[var(--accent)]"
            title={displayTitle}
          >
            {displayTitle}
          </h3>
          {book.chinese_title && (
            <p className="mt-0.5 truncate text-[11px] leading-tight text-[var(--ink-secondary)]" title={book.title}>
              原名 · {book.title}
            </p>
          )}
          <p className="mt-0.5 truncate text-[11px] leading-tight text-[var(--ink-muted)]" title={subtitleTooltip}>
            {book.description || book.source_path}
          </p>
        </div>

        {book.tags.length > 0 && (
          <div className="flex min-w-0 flex-wrap items-center gap-1">
            {book.tags.slice(0, MAX_VISIBLE_TAGS).map((t) => (
              <span
                key={t.id}
                title={t.name}
                className="inline-flex max-w-full min-w-0 items-center gap-1 rounded-full border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 text-[10px] leading-tight text-[var(--ink-secondary)]"
              >
                <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ backgroundColor: t.color }} />
                <span className="truncate">{t.name}</span>
              </span>
            ))}
            {hiddenTags.length > 0 && (
              <span
                className="shrink-0 text-[10px] leading-tight text-[var(--ink-muted)]"
                title={hiddenTags.map((t) => t.name).join('、')}
              >
                +{hiddenTags.length}
              </span>
            )}
          </div>
        )}

        {/* 进度区与操作栏统一底对齐，保证同一行卡片视觉平齐 */}
        <div className="mt-auto space-y-2 pt-1">
          <div className="space-y-1" title={`已完成 ${donePages} / ${totalPages} 页（${progressPct}%）`}>
            <div className="flex items-center justify-between gap-1.5 text-[11px] leading-none text-[var(--ink-secondary)]">
              <span className="min-w-0 truncate tabular-nums">
                {isCompleted ? '已完成' : '已译'} {donePages}/{totalPages}
              </span>
              <span className="shrink-0 font-mono text-[10px] tabular-nums text-[var(--ink-muted)]">
                {progressPct}%
              </span>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-muted)]">
              <div
                className={cn(
                  'h-full rounded-full transition-all',
                  isCompleted ? 'bg-[var(--success)]' : 'bg-[var(--accent)]',
                )}
                style={{ width: `${progressPct}%` }}
              />
            </div>
          </div>

          <div className="space-y-1 border-t border-[var(--border)] pt-2">
            <div className="grid grid-cols-2 gap-1.5">
              <Button
                size="sm"
                variant="primary"
                className="h-7 min-w-0 gap-1 px-1.5 text-xs"
                onClick={() => onOpenWorkbench(book.id)}
              >
                <Sparkles className="h-3 w-3 shrink-0" />
                <span className="truncate">工作台</span>
              </Button>
              <Button
                size="sm"
                variant="outline"
                className="h-7 min-w-0 gap-1 px-1.5 text-xs"
                onClick={() => onOpenReader(book.id)}
              >
                <BookOpen className="h-3 w-3 shrink-0" />
                <span className="truncate">阅读</span>
              </Button>
            </div>
            <div className="grid grid-cols-3 gap-1">
              <Button
                size="icon"
                variant="ghost"
                className="h-6 w-full rounded-md text-[var(--ink-muted)] hover:text-[var(--ink)]"
                title="详情与章节"
                aria-label="详情与章节"
                onClick={() => onOpenDetail(book)}
              >
                <FolderOpen className="h-3.5 w-3.5" />
              </Button>
              <Button
                size="icon"
                variant="ghost"
                className="h-6 w-full rounded-md text-[var(--ink-muted)] hover:text-[var(--ink)]"
                title="编辑信息"
                aria-label="编辑信息"
                onClick={() => onEditBook(book)}
              >
                <Pencil className="h-3.5 w-3.5" />
              </Button>
              <Button
                size="icon"
                variant="ghost"
                className="h-6 w-full rounded-md text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                title="从书架移除（不删除磁盘原文件）"
                aria-label="从书架移除"
                onClick={() => onRequestDelete(book)}
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
        </div>
      </div>
    </Card>
  );
}
