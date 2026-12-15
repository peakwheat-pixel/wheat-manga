import { useState } from 'react';
import { BookOpen, CheckSquare, FolderOpen, Layers, Pencil, Sparkles, Square, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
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
  const progressPct = totalPages > 0 ? Math.round((donePages / totalPages) * 100) : 0;

  return (
    <Card
      className={cn(
        'flex flex-col overflow-hidden transition-shadow hover:shadow-md',
        checked && 'ring-2 ring-[var(--accent)]',
        index >= 12 && 'shelf-card-deferred',
      )}
    >
      <div
        onClick={() => (batchMode ? onToggleChecked(book.id) : onOpenDetail(book))}
        className="relative aspect-[3/4] w-full cursor-pointer overflow-hidden bg-[var(--surface-muted)]"
        title={batchMode ? '点击勾选/取消' : '点击查看书籍详情与章节'}
      >
        {coverSrc && !coverFailed ? (
          <img
            src={coverSrc}
            alt={book.title}
            loading={index < 8 ? 'eager' : 'lazy'}
            decoding="async"
            onError={() => setFailedSrc(coverSrc)}
            className="h-full w-full object-cover"
          />
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-xs text-[var(--ink-muted)]">
            <Layers className="h-8 w-8 opacity-60" />
            <span>{coverSrc ? '封面加载失败' : '暂无页面（点击添加章节）'}</span>
          </div>
        )}

        <div className="absolute top-2 left-2 flex flex-wrap gap-1">
          <Badge tone="neutral">{SOURCE_LABELS[book.source_type]}</Badge>
          <Badge tone="accent">{book.page_count} 页</Badge>
          {book.chapter_count > 0 && <Badge tone="neutral">{book.chapter_count} 章</Badge>}
        </div>

        {batchMode ? (
          <div className="absolute top-2 right-2 rounded bg-[var(--surface)]/90 p-1 shadow">
            {checked ? <CheckSquare className="h-4 w-4 text-[var(--accent)]" /> : <Square className="h-4 w-4 text-[var(--ink-muted)]" />}
          </div>
        ) : book.failed_count > 0 ? (
          <div className="absolute top-2 right-2">
            <Badge tone="danger">失败 {book.failed_count} 页</Badge>
          </div>
        ) : null}
      </div>

      <div className="flex flex-1 flex-col gap-2.5 p-3.5">
        <div onClick={() => onOpenDetail(book)} className="cursor-pointer">
          <h3 className="line-clamp-1 text-sm font-semibold text-[var(--ink)] hover:text-[var(--accent)]" title={book.chinese_title || book.title}>
            {book.chinese_title || book.title}
          </h3>
          {book.chinese_title && <p className="truncate text-xs" title={book.title}>原名 · {book.title}</p>}
          <p className="mt-0.5 truncate text-xs text-[var(--ink-muted)]" title={book.source_path}>
            {book.description || book.source_path}
          </p>
        </div>

        {book.tags.length > 0 && (
          <div className="flex flex-wrap gap-1">
            {book.tags.slice(0, 4).map((t) => (
              <span
                key={t.id}
                className="inline-flex items-center gap-1 rounded-full border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5 text-[11px] text-[var(--ink-secondary)]"
              >
                <span className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: t.color }} />
                {t.name}
              </span>
            ))}
            {book.tags.length > 4 && (
              <span className="text-[11px] text-[var(--ink-muted)]">+{book.tags.length - 4}</span>
            )}
          </div>
        )}

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px] text-[var(--ink-secondary)]">
            <span>已完成 {donePages} / {totalPages} 页</span>
            <span className="font-mono tabular-nums">{progressPct}%</span>
          </div>
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-muted)]">
            <div
              className={cn(
                'h-full rounded-full transition-all',
                progressPct === 100 && book.failed_count === 0 ? 'bg-[var(--success)]' : 'bg-[var(--accent)]',
              )}
              style={{ width: `${progressPct}%` }}
            />
          </div>
        </div>

        <div className="mt-auto flex items-center justify-between gap-1.5 border-t border-[var(--border)] pt-2.5">
          <div className="flex min-w-0 items-center gap-1.5">
            <Button size="sm" variant="primary" className="h-8 px-2.5 whitespace-nowrap" onClick={() => onOpenWorkbench(book.id)}>
              <Sparkles className="h-3.5 w-3.5 shrink-0" />
              工作台
            </Button>
            <Button size="sm" variant="outline" className="h-8 px-2.5 whitespace-nowrap" onClick={() => onOpenReader(book.id)}>
              <BookOpen className="h-3.5 w-3.5 shrink-0" />
              阅读
            </Button>
          </div>
          <div className="flex shrink-0 items-center gap-0.5">
            <Button size="icon" variant="ghost" className="h-7 w-7" title="详情与章节" onClick={() => onOpenDetail(book)}>
              <FolderOpen className="h-3.5 w-3.5" />
            </Button>
            <Button size="icon" variant="ghost" className="h-7 w-7" title="编辑信息" onClick={() => onEditBook(book)}>
              <Pencil className="h-3.5 w-3.5" />
            </Button>
            <Button
              size="icon"
              variant="ghost"
              className="h-7 w-7"
              title="从书架移除（不删除磁盘原文件）"
              onClick={() => onRequestDelete(book)}
            >
              <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
            </Button>
          </div>
        </div>
      </div>
    </Card>
  );
}
