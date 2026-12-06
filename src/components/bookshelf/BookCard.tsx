import { BookOpen, Download, FolderSearch, Sparkles, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { nmBookCoverUrl } from '@/lib/tauri';
import type { BookSummary, LanguageHint, SfxPolicy } from '@/lib/types';
import { cn } from '@/lib/utils';

interface BookCardProps {
  book: BookSummary;
  index: number;
  onOpenWorkbench: (bookId: string) => void;
  onOpenReader: (bookId: string) => void;
  onUpdateOptions: (bookId: string, languageHint: LanguageHint, sfxPolicy: SfxPolicy) => void;
  onRevealSource: (bookId: string) => void;
  onExportBook: (book: BookSummary) => void;
  onRequestDelete: (book: BookSummary) => void;
}

const SOURCE_LABELS: Record<BookSummary['source_type'], string> = {
  folder: '文件夹',
  zip: 'ZIP',
  cbz: 'CBZ',
  pdf: 'PDF',
  images: '散图集',
};

export function BookCard({
  book,
  index,
  onOpenWorkbench,
  onOpenReader,
  onUpdateOptions,
  onRevealSource,
  onExportBook,
  onRequestDelete,
}: BookCardProps) {
  const coverSrc = nmBookCoverUrl(book.id);
  const totalPages = Math.max(0, book.page_count);
  const donePages = Math.max(0, Math.min(book.done_count, totalPages));
  const progressPct = totalPages > 0 ? Math.round((donePages / totalPages) * 100) : 0;

  return (
    <Card
      className={cn(
        'flex flex-col overflow-hidden transition-shadow hover:shadow-md',
        index >= 12 && 'shelf-card-deferred',
      )}
    >
      <div className="relative aspect-[3/4] w-full overflow-hidden bg-[var(--surface-muted)]">
        <img
          src={coverSrc}
          alt={book.title}
          loading={index < 8 ? 'eager' : 'lazy'}
          decoding="async"
          className="h-full w-full object-cover"
        />
        <div className="absolute top-2 left-2 flex gap-1.5">
          <Badge tone="neutral">{SOURCE_LABELS[book.source_type]}</Badge>
          <Badge tone="accent">{book.page_count} 页</Badge>
        </div>
        {book.failed_count > 0 && (
          <div className="absolute top-2 right-2">
            <Badge tone="danger">失败 {book.failed_count} 页</Badge>
          </div>
        )}
      </div>

      <div className="flex flex-1 flex-col gap-3 p-3.5">
        <div>
          <h3 className="line-clamp-1 text-sm font-semibold text-[var(--ink)]" title={book.title}>
            {book.title}
          </h3>
          <p className="mt-0.5 truncate text-xs text-[var(--ink-muted)]" title={book.source_path}>
            {book.source_path}
          </p>
        </div>

        <div className="space-y-1">
          <div className="flex items-center justify-between text-[11px] text-[var(--ink-secondary)]">
            <span>已完成 {donePages} / {totalPages} 页</span>
            <span className="font-mono">{progressPct}%</span>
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

        <div className="grid grid-cols-2 gap-1.5">
          <Select
            className="h-8 text-xs"
            value={book.language_hint}
            onChange={(e) =>
              onUpdateOptions(book.id, e.target.value as LanguageHint, book.sfx_policy)
            }
          >
            <option value="auto">自动</option>
            <option value="ja">日语</option>
            <option value="ko">韩语</option>
          </Select>

          <Select
            className="h-8 text-xs"
            value={book.sfx_policy}
            onChange={(e) =>
              onUpdateOptions(book.id, book.language_hint, e.target.value as SfxPolicy)
            }
          >
            <option value="skip">跳过拟声词</option>
            <option value="translate">翻译拟声词</option>
          </Select>
        </div>

        <div className="mt-auto flex items-center justify-between gap-1.5 border-t border-[var(--border)] pt-2.5">
          <div className="flex gap-1.5">
            <Button size="sm" variant="primary" onClick={() => onOpenWorkbench(book.id)}>
              <Sparkles className="h-3.5 w-3.5" />
              工作台
            </Button>
            <Button size="sm" variant="outline" onClick={() => onOpenReader(book.id)}>
              <BookOpen className="h-3.5 w-3.5" />
              阅读
            </Button>
          </div>
          <div className="flex gap-1">
            <Button
              size="icon"
              variant="ghost"
              title="所见即所得导出 (ZIP / PDF)"
              onClick={() => onExportBook(book)}
            >
              <Download className="h-4 w-4" />
            </Button>
            <Button
              size="icon"
              variant="ghost"
              title="打开原图所在文件夹"
              onClick={() => onRevealSource(book.id)}
            >
              <FolderSearch className="h-4 w-4" />
            </Button>
            <Button
              size="icon"
              variant="ghost"
              title="从书架移除（不删除磁盘原文件）"
              onClick={() => onRequestDelete(book)}
            >
              <Trash2 className="h-4 w-4 text-[var(--danger)]" />
            </Button>
          </div>
        </div>
      </div>
    </Card>
  );
}
