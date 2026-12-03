import { useEffect, useState } from 'react';
import { FolderSearch, Image as ImageIcon, Layers } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { api, nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type { BookSummary, PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  onSelectBook: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchPage({
  books,
  selectedBookId,
  onSelectBook,
  onNotify,
}: WorkbenchPageProps) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [activePageIdx, setActivePageIdx] = useState(0);
  const [viewMode, setViewMode] = useState<'raw' | 'clean'>('raw');

  useEffect(() => {
    if (!selectedBookId) {
      setPages([]);
      return;
    }
    setActivePageIdx(0);
    api
      .listBookPages(selectedBookId)
      .then(setPages)
      .catch((err) => onNotify('error', String(err)));
  }, [selectedBookId, onNotify]);

  const activeBook = books.find((b) => b.id === selectedBookId) ?? null;
  const activePage = pages[activePageIdx] ?? null;

  if (!activeBook) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <Layers className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先在书架选择一本书进入工作台</p>
        {books.length > 0 && (
          <Select
            className="mt-4 w-64"
            value=""
            onChange={(e) => e.target.value && onSelectBook(e.target.value)}
          >
            <option value="">快速选择书籍...</option>
            {books.map((b) => (
              <option key={b.id} value={b.id}>
                {b.title}
              </option>
            ))}
          </Select>
        )}
      </Card>
    );
  }

  const imageSrc = activePage
    ? viewMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : nmPageRawUrl(activePage.id)
    : '';

  return (
    <div className="flex h-full flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-bold text-[var(--ink)]">工作台 · {activeBook.title}</h1>
          <p className="text-xs text-[var(--ink-muted)]">
            阶段 1 原图/底图受控协议闭环（AI 7 阶段流水线与画布精修将在阶段 2/3 接入）。
          </p>
        </div>

        <div className="flex items-center gap-2">
          <Button
            size="sm"
            variant={viewMode === 'raw' ? 'primary' : 'outline'}
            onClick={() => setViewMode('raw')}
          >
            原图 (nm://raw)
          </Button>
          <Button
            size="sm"
            variant={viewMode === 'clean' ? 'primary' : 'outline'}
            onClick={() => setViewMode('clean')}
          >
            擦除底图 (缺失自动回退)
          </Button>
          {activePage && (
            <Button
              size="sm"
              variant="outline"
              onClick={async () => {
                try {
                  await api.revealBookSource(activeBook.id, activePage.id);
                } catch (err) {
                  onNotify('error', String(err));
                }
              }}
            >
              <FolderSearch className="h-3.5 w-3.5" />
              定位原图
            </Button>
          )}
        </div>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 lg:grid-cols-[260px_1fr]">
        <Card className="overflow-y-auto p-2.5">
          <div className="mb-2 px-2 text-xs font-semibold text-[var(--ink-muted)]">
            页面列表（{pages.length}）
          </div>
          <div className="space-y-1">
            {pages.map((p, idx) => (
              <button
                key={p.id}
                type="button"
                onClick={() => setActivePageIdx(idx)}
                className={cn(
                  'flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left text-xs transition-colors cursor-pointer',
                  idx === activePageIdx
                    ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium'
                    : 'hover:bg-[var(--surface-muted)] text-[var(--ink-secondary)]',
                )}
              >
                <span className="truncate">
                  第 {p.page_index + 1} 页 · {p.width}×{p.height}
                </span>
                {p.is_webtoon_strip && <Badge tone="amber">条漫</Badge>}
              </button>
            ))}
          </div>
        </Card>

        <Card className="flex flex-col overflow-hidden p-4">
          {activePage ? (
            <>
              <div className="mb-3 flex flex-wrap items-center gap-2 text-xs">
                <Badge tone="neutral">总状态：{activePage.status}</Badge>
                <Badge tone="accent">翻译：{activePage.translate_status}</Badge>
                <Badge tone="success">擦除：{activePage.inpaint_status}</Badge>
                <span className="truncate text-[var(--ink-muted)]">{activePage.rel_path}</span>
              </div>
              <div className="flex flex-1 items-center justify-center overflow-auto rounded-lg bg-slate-950/5 p-3">
                <img
                  src={imageSrc}
                  alt={`第 ${activePage.page_index + 1} 页`}
                  className="max-h-full max-w-full object-contain shadow-sm"
                />
              </div>
            </>
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center text-sm text-[var(--ink-muted)]">
              <ImageIcon className="h-8 w-8" />
              <span className="mt-2">该书籍暂无页面</span>
            </div>
          )}
        </Card>
      </div>
    </div>
  );
}
