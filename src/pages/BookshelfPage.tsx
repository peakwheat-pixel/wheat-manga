import { useEffect, useMemo, useState } from 'react';
import { Library, Search } from 'lucide-react';
import { BookCard } from '@/components/bookshelf/BookCard';
import { ImportMenu } from '@/components/bookshelf/ImportMenu';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { BookSummary, LanguageHint, SfxPolicy } from '@/lib/types';

interface BookshelfPageProps {
  books: BookSummary[];
  onRefreshBooks: () => Promise<void>;
  onOpenWorkbench: (bookId: string) => void;
  onOpenReader: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function BookshelfPage({
  books,
  onRefreshBooks,
  onOpenWorkbench,
  onOpenReader,
  onNotify,
}: BookshelfPageProps) {
  const [query, setQuery] = useState('');
  const [busy, setBusy] = useState(false);
  const [languageHint, setLanguageHint] = useState<LanguageHint>('auto');
  const [sfxPolicy, setSfxPolicy] = useState<SfxPolicy>('skip');
  const [deletingBook, setDeletingBook] = useState<BookSummary | null>(null);
  const [exportingBook, setExportingBook] = useState<BookSummary | null>(null);

  useEffect(() => {
    api.getSettingsMap()
      .then((m) => {
        const def = m['default.sfx_policy'];
        if (def === 'translate' || def === 'skip') setSfxPolicy(def);
      })
      .catch(() => {});
  }, []);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return books;
    return books.filter(
      (b) => b.title.toLowerCase().includes(q) || b.source_path.toLowerCase().includes(q),
    );
  }, [books, query]);

  const runImport = async (fn: () => Promise<BookSummary>) => {
    setBusy(true);
    try {
      const added = await fn();
      await onRefreshBooks();
      onNotify('info', `已只读导入《${added.title}》（共 ${added.page_count} 页）`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUpdateOptions = async (
    bookId: string,
    lang: LanguageHint,
    sfx: SfxPolicy,
  ) => {
    try {
      await api.updateBookOptions(bookId, lang, sfx);
      await onRefreshBooks();
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleRevealSource = async (bookId: string) => {
    try {
      await api.revealBookSource(bookId);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleConfirmDelete = async () => {
    if (!deletingBook) return;
    const target = deletingBook;
    setDeletingBook(null);
    try {
      await api.deleteBook(target.id);
      await onRefreshBooks();
      onNotify('info', `已从书架移除《${target.title}》（原始磁盘文件未受影响）`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-col gap-4 md:flex-row md:items-center md:justify-between">
        <div>
          <h1 className="text-xl font-bold text-[var(--ink)]">书架</h1>
          <p className="mt-1 text-sm text-[var(--ink-muted)]">
            ReferencedSource 只读索引模式：支持文件夹、ZIP/CBZ、PDF 与零散多图，绝不复制或修改原文件。
          </p>
        </div>

        <ImportMenu
          busy={busy}
          languageHint={languageHint}
          sfxPolicy={sfxPolicy}
          onLanguageHintChange={setLanguageHint}
          onSfxPolicyChange={setSfxPolicy}
          onImportFolder={(p) => runImport(() => api.importFolder(p, languageHint, sfxPolicy))}
          onImportArchive={(p) => runImport(() => api.importArchive(p, languageHint, sfxPolicy))}
          onImportPdf={(p) => runImport(() => api.importPdf(p, languageHint, sfxPolicy))}
          onImportImages={(ps) => runImport(() => api.importImages(ps, languageHint, sfxPolicy))}
        />
      </div>

      <div className="relative max-w-sm">
        <Search className="pointer-events-none absolute top-2.5 left-3 h-4 w-4 text-[var(--ink-muted)]" />
        <Input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="搜索书名或路径..."
          className="pl-9"
        />
      </div>

      {filtered.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-[var(--border)] bg-[var(--surface)] py-16 text-center">
          <Library className="h-10 w-10 text-[var(--ink-muted)]" />
          <p className="mt-3 text-sm font-medium text-[var(--ink)]">
            {books.length === 0 ? '书架暂无漫画' : '未匹配到相关书籍'}
          </p>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            点击上方导入按钮选择本地文件夹、ZIP/CBZ、PDF 或散图集合。
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5">
          {filtered.map((book, idx) => (
            <BookCard
              key={book.id}
              book={book}
              index={idx}
              onOpenWorkbench={onOpenWorkbench}
              onOpenReader={onOpenReader}
              onUpdateOptions={handleUpdateOptions}
              onRevealSource={handleRevealSource}
              onExportBook={setExportingBook}
              onRequestDelete={setDeletingBook}
            />
          ))}
        </div>
      )}

      <ConfirmDialog
        open={deletingBook !== null}
        title="从书架移除书籍？"
        description={
          deletingBook
            ? `确定要移除《${deletingBook.title}》的书架索引与擦除缓存吗？磁盘上的原始漫画文件不会被删除。`
            : ''
        }
        confirmLabel="确认移除"
        cancelLabel="保留"
        destructive
        onConfirm={handleConfirmDelete}
        onCancel={() => setDeletingBook(null)}
      />

      <ExportBookModal
        open={exportingBook !== null}
        book={exportingBook}
        onClose={() => setExportingBook(null)}
        onNotify={onNotify}
      />
    </div>
  );
}
