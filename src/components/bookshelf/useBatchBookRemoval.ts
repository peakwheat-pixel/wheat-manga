import { useState } from 'react';
import { api } from '@/lib/tauri';
import type { BookSummary } from '@/lib/types';

export function useBatchBookRemoval(
  books: BookSummary[],
  refresh: () => Promise<void>,
  notify: (kind: 'info' | 'error', text: string) => void,
) {
  const [active, setActive] = useState(false);
  const [selected, setSelected] = useState<string[]>([]);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [failures, setFailures] = useState<{ bookId: string; title: string; error: string }[]>([]);

  const toggle = () => {
    setActive((value) => !value);
    setSelected([]);
  };

  const toggleBook = (id: string) => {
    if (removing) return;
    setSelected((current) => current.includes(id) ? current.filter((item) => item !== id) : [...current, id]);
  };

  const remove = async () => {
    setConfirmOpen(false);
    if (removing || selected.length === 0) return;
    setRemoving(true);
    setFailures([]);
    let kind: 'info' | 'error' = 'info';
    let message: string;
    try {
      const result = await api.batchDeleteBooks(selected);
      const removed = result.removed_book_ids.length;
      const titles = new Map(books.map((book) => [book.id, book.title]));
      setFailures(result.failures.map(({ book_id, error }) => ({
        bookId: book_id, title: titles.get(book_id) ?? book_id, error,
      })));
      message = `已批量移除 ${removed} 本书籍（磁盘原文件未受影响）`;
      if (result.failures.length > 0) {
        kind = 'error';
        message = `已移除 ${removed} 本书籍，${result.failures.length} 本移除失败`;
      }
    } catch (err) {
      kind = 'error';
      message = `未能取得批量移除结果，请核对书架（${String(err)}）`;
    }
    setSelected([]);
    setActive(false);
    notify(kind, message);
    try {
      await refresh();
    } catch (err) {
      notify('error', `${message}。书架刷新失败（${String(err)}）`);
    } finally {
      setRemoving(false);
    }
  };

  return { active, selected, removing, confirmOpen, setConfirmOpen, failures, toggle, toggleBook, remove,
    dismissFailures: () => setFailures([]) };
}
