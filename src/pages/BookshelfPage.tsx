import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { BookPlus, CheckSquare, FolderSync, Library, Search, Tag, Trash2, Upload, Zap } from 'lucide-react';
import { TitleButton } from '@/components/bookshelf/TitleButton';
import { BookCard } from '@/components/bookshelf/BookCard';
import { BookDetailModal } from '@/components/bookshelf/BookDetailModal';
import { BookFormModal, type BookFormMode } from '@/components/bookshelf/BookFormModal';
import { ImportMenu } from '@/components/bookshelf/ImportMenu';
import { MigrateSourcePrefixModal } from '@/components/bookshelf/MigrateSourcePrefixModal';
import { TagManagerModal } from '@/components/bookshelf/TagManagerModal';
import { WebtoonSplitImportDialog } from '@/components/bookshelf/WebtoonSplitImportDialog';
import { useBatchBookRemoval } from '@/components/bookshelf/useBatchBookRemoval';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input, Select } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { BookSummary, LanguageHint, SfxPolicy, TagItem } from '@/lib/types';

type StatusFilter = 'all' | 'unstarted' | 'in_progress' | 'done' | 'failed';

interface BookshelfPageProps {
  books: BookSummary[];
  onRefreshBooks: () => Promise<void>;
  onOpenWorkbench: (bookId: string, pageIndex?: number) => void;
  onOpenReader: (bookId: string, pageIndex?: number) => void;
  onOpenQuickWorkspace: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function BookshelfPage({
  books,
  onRefreshBooks,
  onOpenWorkbench,
  onOpenReader,
  onOpenQuickWorkspace,
  onNotify,
}: BookshelfPageProps) {
  const [query, setQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all');
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [tags, setTags] = useState<TagItem[]>([]);
  const [busy, setBusy] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [languageHint, setLanguageHint] = useState<LanguageHint>('auto');
  const [sfxPolicy, setSfxPolicy] = useState<SfxPolicy>('skip');
  const batch = useBatchBookRemoval(books, onRefreshBooks, onNotify);
  const [deletingBook, setDeletingBook] = useState<BookSummary | null>(null);
  const [exportingBook, setExportingBook] = useState<BookSummary | null>(null);
  const [detailBookId, setDetailBookId] = useState<string | null>(null);
  const [formMode, setFormMode] = useState<BookFormMode | null>(null);
  const [tagManagerOpen, setTagManagerOpen] = useState(false);
  const [migrateOpen, setMigrateOpen] = useState(false);
  const [webtoonSplitOpen, setWebtoonSplitOpen] = useState(false);

  const loadTags = useCallback(async () => {
    try {
      setTags(await api.listTags());
    } catch {
      // 忽略首次加载错误
    }
  }, []);

  useEffect(() => {
    void loadTags();
    api.getSettingsMap()
      .then((m) => {
        const def = m['default.sfx_policy'];
        if (def === 'translate' || def === 'skip') setSfxPolicy(def);
      })
      .catch(() => {});
  }, [loadTags]);

  const shelfBooks = useMemo(() => books.filter((b) => !b.is_quick_workspace), [books]);
  const detailBook = useMemo(() => shelfBooks.find((b) => b.id === detailBookId) ?? null, [shelfBooks, detailBookId]);

  const dropStateRef = useRef({ languageHint, sfxPolicy, detailBookId, onRefreshBooks, onNotify });
  dropStateRef.current = { languageHint, sfxPolicy, detailBookId, onRefreshBooks, onNotify };

  useEffect(() => {
    let alive = true;
    const unlistenPromise = getCurrentWebview().onDragDropEvent((event) => {
      if (!alive) return;
      const payload = event.payload;
      if (payload.type === 'enter' || payload.type === 'over') {
        setDragOver(true);
      } else if (payload.type === 'leave') {
        setDragOver(false);
      } else if (payload.type === 'drop') {
        setDragOver(false);
        if (!payload.paths?.length) return;
        const { languageHint: lh, sfxPolicy: sp, detailBookId: targetId, onRefreshBooks: refresh, onNotify: notify } = dropStateRef.current;
        setBusy(true);
        void api.importDroppedPaths(payload.paths, lh, sp, targetId ?? undefined)
          .then(async (book) => {
            await refresh();
            notify('info', targetId ? `已将拖入内容追加为《${book.title}》新章节` : `已拖拽只读导入《${book.title}》（共 ${book.page_count} 页）`);
          })
          .catch((err) => notify('error', String(err)))
          .finally(() => setBusy(false));
      }
    });
    return () => {
      alive = false;
      void unlistenPromise.then((u) => u()).catch(() => {});
    };
  }, []);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return shelfBooks.filter((b) => {
      if (q && !b.title.toLowerCase().includes(q) && !b.chinese_title?.toLowerCase().includes(q) && !b.source_path.toLowerCase().includes(q) && !b.description.toLowerCase().includes(q)) return false;
      if (tagFilter && !b.tags.some((t) => t.id === tagFilter)) return false;
      if (statusFilter === 'unstarted') return b.done_count === 0 && b.failed_count === 0;
      if (statusFilter === 'in_progress') return b.done_count > 0 && b.done_count < b.page_count;
      if (statusFilter === 'done') return b.page_count > 0 && b.done_count >= b.page_count && b.failed_count === 0;
      if (statusFilter === 'failed') return b.failed_count > 0;
      return true;
    });
  }, [shelfBooks, query, tagFilter, statusFilter]);

  const runImport = async (fn: () => Promise<BookSummary>) => {
    setBusy(true);
    try {
      const added = await fn();
      await onRefreshBooks();
      onNotify('info', `已只读导入《${added.title}》（共 ${added.chapter_count} 章，${added.page_count} 页）`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmDelete = async () => {
    if (!deletingBook) return;
    const target = deletingBook;
    setDeletingBook(null);
    try {
      await api.deleteBook(target.id);
      if (detailBookId === target.id) setDetailBookId(null);
      await onRefreshBooks();
      onNotify('info', `已从书架移除《${target.title}》（原始磁盘文件未受影响）`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  return (
    <div className="relative space-y-4">
      {dragOver && (
        <div className="fixed inset-0 z-40 flex flex-col items-center justify-center border-4 border-dashed border-[var(--accent)] bg-[var(--surface)]/90 text-center backdrop-blur-xs pointer-events-none">
          <Upload className="h-12 w-12 text-[var(--accent)]" />
          <p className="mt-3 text-base font-bold text-[var(--ink)]">
            {detailBook ? `松开即可作为新章节导入《${detailBook.title}》` : '松开即可只读导入文件夹、ZIP/CBZ、PDF 或多图'}
          </p>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">ReferencedSource 只读引用，绝不复制或改动原文件</p>
        </div>
      )}

      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-[var(--ink)]">书架</h1>
          <p className="mt-0.5 text-xs text-[var(--ink-muted)]">
            支持多章节混源书目、标签管理与窗口直接拖拽导入（ReferencedSource 只读索引）。
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="primary" disabled={busy} onClick={() => setFormMode({ kind: 'create' })}>
            <BookPlus className="h-4 w-4" />+ 新建书籍
          </Button>
          <ImportMenu
            busy={busy} languageHint={languageHint} sfxPolicy={sfxPolicy}
            onLanguageHintChange={setLanguageHint} onSfxPolicyChange={setSfxPolicy}
            onImportFolder={(p) => void runImport(() => api.importFolder(p, languageHint, sfxPolicy))}
            onImportArchive={(p) => void runImport(() => api.importArchive(p, languageHint, sfxPolicy))}
            onImportPdf={(p) => void runImport(() => api.importPdf(p, languageHint, sfxPolicy))}
            onImportImages={(ps) => void runImport(() => api.importImages(ps, languageHint, sfxPolicy))}
            onOpenWebtoonSplit={() => setWebtoonSplitOpen(true)}
          />
          <Button variant="outline" onClick={() => setTagManagerOpen(true)}><Tag className="h-4 w-4" />管理标签</Button>
          <Button variant="secondary" onClick={() => void onOpenQuickWorkspace()}><Zap className="h-4 w-4" />快速翻译</Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <div className="relative min-w-56 flex-1 max-w-xs">
          <Search className="pointer-events-none absolute top-2.5 left-3 h-4 w-4 text-[var(--ink-muted)]" />
          <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="搜索原名、译名、备注或路径..." className="pl-9" />
        </div>
        <Select className="w-36 text-xs" value={statusFilter} onChange={(e) => setStatusFilter(e.target.value as StatusFilter)}>
          <option value="all">全部状态 ({shelfBooks.length})</option>
          <option value="unstarted">未开始</option>
          <option value="in_progress">进行中</option>
          <option value="done">已完成</option>
          <option value="failed">有失败页</option>
        </Select>
        <Button size="sm" variant={batch.active ? 'primary' : 'outline'} disabled={batch.removing} onClick={batch.toggle}>
          <CheckSquare className="h-3.5 w-3.5" />{batch.active ? '退出批量管理' : '批量管理'}
        </Button>
        <TitleButton books={batch.active ? shelfBooks.filter(b => batch.selected.includes(b.id)) : filtered}
          refresh={onRefreshBooks} disabled={batch.removing} />
        <Button size="sm" variant="outline" disabled={batch.removing} onClick={() => setMigrateOpen(true)}>
          <FolderSync className="h-3.5 w-3.5" />路径迁移
        </Button>
        {batch.active && batch.selected.length > 0 && (
          <Button size="sm" variant="danger" disabled={batch.removing} onClick={() => batch.setConfirmOpen(true)}>
            <Trash2 className="h-3.5 w-3.5" />批量移除 ({batch.selected.length})
          </Button>
        )}
      </div>

      {batch.failures.length > 0 && (
        <div className="space-y-1 rounded-lg border border-red-300 bg-[var(--danger-soft)] p-3 text-sm text-[var(--danger)]">
          <div className="flex items-center justify-between gap-2">
            <span>批量移除失败明细（{batch.failures.length} 本）</span>
            <Button size="sm" variant="ghost" onClick={batch.dismissFailures}>关闭明细</Button>
          </div>
          <ul className="max-h-40 list-disc overflow-auto break-words pl-5">
            {batch.failures.map(({ bookId, title, error }) => <li key={bookId}>《{title}》：{error}</li>)}
          </ul>
        </div>
      )}

      {tags.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <span className="text-[var(--ink-muted)]">标签筛选：</span>
          <button
            type="button"
            onClick={() => setTagFilter(null)}
            className={`rounded-full border px-2.5 py-0.5 cursor-pointer ${!tagFilter ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'border-[var(--border)] bg-[var(--surface)] text-[var(--ink-secondary)]'}`}
          >
            全部
          </button>
          {tags.map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setTagFilter((cur) => (cur === t.id ? null : t.id))}
              className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 cursor-pointer ${tagFilter === t.id ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'border-[var(--border)] bg-[var(--surface)] text-[var(--ink-secondary)]'}`}
            >
              <span className="h-2 w-2 rounded-full" style={{ backgroundColor: t.color }} />{t.name}
            </button>
          ))}
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-[var(--border)] bg-[var(--surface)] py-16 text-center">
          <Library className="h-10 w-10 text-[var(--ink-muted)]" />
          <p className="mt-3 text-sm font-medium text-[var(--ink)]">{shelfBooks.length === 0 ? '书架暂无漫画' : '未匹配到相关书籍'}</p>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">点击「+ 新建书籍」、使用「快速导入成书」，或直接将文件夹/压缩包/PDF/图片拖入窗口。</p>
        </div>
      ) : (
        <div className="grid grid-cols-[repeat(auto-fill,minmax(min(168px,100%),1fr))] gap-3">
          {filtered.map((book, idx) => (
            <BookCard
              key={book.id} book={book} index={idx} batchMode={batch.active} checked={batch.selected.includes(book.id)}
              onToggleChecked={batch.toggleBook}
              onOpenDetail={(b) => setDetailBookId(b.id)}
              onOpenWorkbench={onOpenWorkbench}
              onOpenReader={onOpenReader}
              onEditBook={(b) => setFormMode({ kind: 'edit', book: b })}
              onRequestDelete={setDeletingBook}
            />
          ))}
        </div>
      )}

      <BookDetailModal book={detailBook} onClose={() => setDetailBookId(null)} onEditBook={(b) => setFormMode({ kind: 'edit', book: b })} onOpenWorkbench={onOpenWorkbench} onOpenReader={onOpenReader} onExportBook={setExportingBook} onRefreshBooks={onRefreshBooks} onNotify={onNotify} />
      <BookFormModal mode={formMode} tags={tags} onClose={() => setFormMode(null)} onSaved={async () => { await onRefreshBooks(); }} onNotify={onNotify} />
      <TagManagerModal open={tagManagerOpen} tags={tags} onClose={() => setTagManagerOpen(false)} onChanged={async () => { await loadTags(); await onRefreshBooks(); }} onNotify={onNotify} />
      <MigrateSourcePrefixModal open={migrateOpen} books={shelfBooks} onClose={() => setMigrateOpen(false)} onMigrated={onRefreshBooks} onNotify={onNotify} />
      <ConfirmDialog open={deletingBook !== null} title="从书架移除书籍？" description={deletingBook ? `确定要移除《${deletingBook.title}》的书架索引与擦除缓存吗？磁盘上的原始漫画文件不会被删除。` : ''} confirmLabel="确认移除" cancelLabel="保留" destructive onConfirm={handleConfirmDelete} onCancel={() => setDeletingBook(null)} />
      <ConfirmDialog open={batch.confirmOpen} title={`批量移除选中的 ${batch.selected.length} 本书籍？`} description="仅移除书架索引与应用内缓存，磁盘上的原始漫画文件不会被删除。" confirmLabel="确认批量移除" cancelLabel="取消" destructive onConfirm={() => void batch.remove()} onCancel={() => batch.setConfirmOpen(false)} />
      <ExportBookModal open={exportingBook !== null} book={exportingBook} onClose={() => setExportingBook(null)} onNotify={onNotify} />
      <WebtoonSplitImportDialog
        open={webtoonSplitOpen} defaultLanguageHint={languageHint} defaultSfxPolicy={sfxPolicy}
        onClose={() => setWebtoonSplitOpen(false)}
        onImported={async ({ book, report }) => {
          await onRefreshBooks();
          onNotify('info', `已智能切图导入《${book.title}》：${report.input_image_count}→${report.output_image_count} 张（纯色留白 ${report.solid_seam_cuts} 刀，${book.chapter_count} 章）`);
        }}
      />
    </div>
  );
}
