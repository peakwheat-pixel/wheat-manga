import { useEffect, useState } from 'react';
import { BookOpen, ChevronLeft, ChevronRight } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { api, nmPageRawUrl } from '@/lib/tauri';
import type { BookSummary, PageItem, ReadingStateItem } from '@/lib/types';

interface ReaderPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  onSelectBook: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function ReaderPage({
  books,
  selectedBookId,
  onSelectBook,
  onNotify,
}: ReaderPageProps) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [state, setState] = useState<ReadingStateItem | null>(null);

  useEffect(() => {
    if (!selectedBookId) {
      setPages([]);
      setState(null);
      return;
    }
    Promise.all([api.listBookPages(selectedBookId), api.getReadingState(selectedBookId)])
      .then(([pList, rState]) => {
        setPages(pList);
        setState(rState);
      })
      .catch((err) => onNotify('error', String(err)));
  }, [selectedBookId, onNotify]);

  const updateState = async (patch: Partial<ReadingStateItem>) => {
    if (!state) return;
    const next: ReadingStateItem = { ...state, ...patch };
    setState(next);
    try {
      await api.saveReadingState(next);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const activeBook = books.find((b) => b.id === selectedBookId) ?? null;
  if (!activeBook || !state) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <BookOpen className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先从书架打开一本漫画开始阅读</p>
        {books.length > 0 && (
          <Select
            className="mt-4 w-64"
            value=""
            onChange={(e) => e.target.value && onSelectBook(e.target.value)}
          >
            <option value="">选择书籍...</option>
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

  const pageIdx = Math.min(Math.max(state.current_page_index, 0), Math.max(pages.length - 1, 0));
  const currentPage = pages[pageIdx] ?? null;

  return (
    <div className="flex h-full flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-bold text-[var(--ink)]">阅读器 · {activeBook.title}</h1>
          <p className="text-xs text-[var(--ink-muted)]">
            阅读方向、布局模式与页码已按书籍独立记忆至 SQLite reading_state。
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Select
            value={state.read_direction}
            onChange={(e) =>
              void updateState({ read_direction: e.target.value as ReadingStateItem['read_direction'] })
            }
          >
            <option value="rtl">日漫右开 (RTL)</option>
            <option value="ltr">左翻 (LTR)</option>
            <option value="webtoon">条漫长卷</option>
          </Select>

          <Select
            value={state.layout_mode === 'double' ? 'single' : state.layout_mode}
            onChange={(e) =>
              void updateState({ layout_mode: e.target.value as ReadingStateItem['layout_mode'] })
            }
          >
            <option value="single">单页模式</option>
            <option value="strip">长图瀑布流</option>
          </Select>

          {state.layout_mode !== 'strip' && (
            <div className="flex items-center gap-1">
              <Button
                size="sm"
                variant="outline"
                disabled={pageIdx <= 0}
                onClick={() => void updateState({ current_page_index: pageIdx - 1 })}
              >
                <ChevronLeft className="h-4 w-4" />
                {state.read_direction === 'rtl' ? '上一页 (RTL)' : '上一页'}
              </Button>
              <span className="px-2 text-xs font-medium text-[var(--ink-secondary)]">
                {pages.length > 0 ? `${pageIdx + 1} / ${pages.length}` : '0 / 0'}
              </span>
              <Button
                size="sm"
                variant="outline"
                disabled={pageIdx >= pages.length - 1}
                onClick={() => void updateState({ current_page_index: pageIdx + 1 })}
              >
                {state.read_direction === 'rtl' ? '下一页 (RTL)' : '下一页'}
                <ChevronRight className="h-4 w-4" />
              </Button>
            </div>
          )}
        </div>
      </div>

      <Card className="flex-1 overflow-y-auto bg-slate-950 p-4">
        {state.layout_mode === 'strip' ? (
          <div className="mx-auto flex max-w-3xl flex-col items-center gap-2">
            {pages.map((p) => (
              <img
                key={p.id}
                src={nmPageRawUrl(p.id)}
                alt={`第 ${p.page_index + 1} 页`}
                loading="lazy"
                className="w-full object-contain"
              />
            ))}
          </div>
        ) : currentPage ? (
          <div className="flex h-full items-center justify-center">
            <img
              src={nmPageRawUrl(currentPage.id)}
              alt={`第 ${currentPage.page_index + 1} 页`}
              className="max-h-full max-w-full object-contain"
            />
          </div>
        ) : (
          <div className="flex h-full items-center justify-center text-sm text-slate-400">
            暂无可阅读页面
          </div>
        )}
      </Card>
    </div>
  );
}
