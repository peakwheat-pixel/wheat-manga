import { TitleButton } from './TitleButton';
import { SplitFolderButton } from './SplitFolderButton';
import { ChapterBatchTools } from './ChapterBatchTools';
import { BookSourceRelocateSection } from './BookSourceRelocateSection';
import type { RelocateTarget } from './RelocateSourceModal';
import { useEffect, useMemo, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import {
  ArrowDown, ArrowUp, BookOpen, Check, Download, FileArchive, FileText,
  FolderOpen, FolderSearch, Images, Layers, Pencil, Plus, Sparkles, Trash2, X,
} from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input } from '@/components/ui/Input';
import { ArchiveOrderDialog } from './ArchiveOrderDialog';
import { createLatestRunner } from '@/lib/latestRequest';
import { waitForReadingSaves } from '@/lib/readingSaves';
import { api, nmBookCoverUrl } from '@/lib/tauri';
import type { BookSummary, ChapterSummary } from '@/lib/types';
interface BookDetailModalProps {
  book: BookSummary | null;
  onClose: () => void;
  onEditBook: (book: BookSummary) => void;
  onOpenWorkbench: (bookId: string, pageIndex?: number) => void;
  onOpenReader: (bookId: string, pageIndex?: number) => void;
  onExportBook: (book: BookSummary) => void;
  onRefreshBooks: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}
export function BookDetailModal({
  book, onClose, onEditBook, onOpenWorkbench, onOpenReader, onExportBook, onRefreshBooks, onNotify,
}: BookDetailModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [chapters, setChapters] = useState<ChapterSummary[]>([]);
  const [busy, setBusy] = useState(false);
  const [adding, setAdding] = useState(false);
  const [newTitle, setNewTitle] = useState('');
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameText, setRenameText] = useState('');
  const [pendingDelete, setPendingDelete] = useState<ChapterSummary | null>(null);
  const [coverFailed, setCoverFailed] = useState(false);
  const [orderOpen, setOrderOpen] = useState(false);
  const [relocateTarget, setRelocateTarget] = useState<RelocateTarget | null>(null);
  const [missingChapters, setMissingChapters] = useState<Set<string>>(() => new Set());
  const runLatestChapters = useMemo(() => createLatestRunner(), []);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (book && !el.open) el.showModal();
    if (!book && el.open) el.close();
  }, [book]);
  // 只认最新一次请求的结果：快速切换书籍时，先发后至的旧书章节列表不会覆盖当前书
  const loadChapters = async (bid: string) => {
    const result = await runLatestChapters(() => api.listBookChapters(bid));
    if (!result) return;
    if (result.ok) setChapters(result.value);
    else onNotify('error', String(result.error));
  };
  useEffect(() => {
    setAdding(false);
    setRenamingId(null);
    setCoverFailed(false);
    setPendingDelete(null);
    if (book) void loadChapters(book.id);
    else setChapters([]);
  }, [book?.id, book?.page_count, book?.chapter_count]);
  useEffect(() => { setOrderOpen(false); }, [book?.id]);
  const handleImportChapter = async (sourceType: 'folder' | 'zip' | 'pdf' | 'images') => {
    if (!book) return;
    let paths: string[] = [];
    let resolvedType: 'folder' | 'zip' | 'cbz' | 'pdf' | 'images' = sourceType;
    if (sourceType === 'folder') {
      const p = await openDialog({ directory: true, multiple: false, title: '选择章节文件夹' });
      if (typeof p === 'string') paths = [p];
    } else if (sourceType === 'zip') {
      const p = await openDialog({ multiple: false, title: '选择 ZIP / CBZ', filters: [{ name: '漫画归档', extensions: ['zip', 'cbz'] }] });
      if (typeof p === 'string') {
        paths = [p];
        resolvedType = p.toLowerCase().endsWith('.cbz') ? 'cbz' : 'zip';
      }
    } else if (sourceType === 'pdf') {
      const p = await openDialog({ multiple: false, title: '选择 PDF 文件', filters: [{ name: 'PDF', extensions: ['pdf'] }] });
      if (typeof p === 'string') paths = [p];
    } else {
      const ps = await openDialog({ multiple: true, title: '选择章节图片', filters: [{ name: '图片', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'avif', 'jxl'] }] });
      if (Array.isArray(ps)) paths = ps;
    }
    if (paths.length === 0) return;
    setBusy(true);
    try {
      const ch = await api.importChapterToBook(book.id, newTitle.trim(), resolvedType, paths);
      setNewTitle('');
      setAdding(false);
      await loadChapters(book.id);
      await onRefreshBooks();
      onNotify('info', `已导入章节「${ch.title}」（共 ${ch.page_count} 页）`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };
  const handleMove = async (idx: number, delta: -1 | 1) => {
    if (!book) return;
    const nextIdx = idx + delta;
    if (nextIdx < 0 || nextIdx >= chapters.length) return;
    const next = [...chapters];
    const [moved] = next.splice(idx, 1);
    next.splice(nextIdx, 0, moved);
    setBusy(true);
    try {
      await waitForReadingSaves(book.id);
      await api.reorderChapters(book.id, next.map((c) => c.id));
      await loadChapters(book.id);
      await onRefreshBooks();
    } catch (err) { onNotify('error', String(err)); }
    finally { setBusy(false); }
  };
  const handleRename = async (cid: string) => {
    if (!book || !renameText.trim()) return;
    setBusy(true);
    try {
      await api.renameChapter(cid, renameText.trim());
      setRenamingId(null);
      await loadChapters(book.id);
    } catch (err) { onNotify('error', String(err)); }
    finally { setBusy(false); }
  };
  const handleDeleteChapter = async () => {
    const ch = pendingDelete;
    setPendingDelete(null);
    if (!book || !ch) return;
    setBusy(true);
    try {
      await waitForReadingSaves(book.id);
      await api.deleteChapter(ch.id);
      await loadChapters(book.id);
      await onRefreshBooks();
      onNotify('info', `已删除章节「${ch.title}」（磁盘原文件未受影响）`);
    } catch (err) { onNotify('error', String(err)); }
    finally { setBusy(false); }
  };
  if (!book) return <dialog ref={ref} className="hidden" />;
  const isArchive = (type: string) => type === 'zip' || type === 'cbz';
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current) onClose(); }}
      className="m-auto w-full max-w-3xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <Layers className="h-4 w-4 text-[var(--accent)]" />
          书籍详情与章节管理
        </div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label="关闭"><X className="h-4 w-4" /></Button>
      </div>
      <div className="max-h-[78vh] space-y-5 overflow-y-auto p-5 text-xs">
        <BookSourceRelocateSection
          book={book} chapters={chapters} busy={busy} externalTarget={relocateTarget}
          onClearExternalTarget={() => setRelocateTarget(null)}
          onMissingChaptersChange={setMissingChapters}
          onReload={async () => { setCoverFailed(false); await loadChapters(book.id); await onRefreshBooks(); }}
          onNotify={onNotify}
        />
        <div className="flex flex-col gap-4 sm:flex-row">
          <div className="h-40 w-28 shrink-0 overflow-hidden rounded-lg border border-[var(--border)] bg-[var(--surface-muted)]">
            {book.cover_page_id && !coverFailed ? (
              <img src={nmBookCoverUrl(book.id)} alt={book.title} className="h-full w-full object-cover" onError={() => setCoverFailed(true)} />
            ) : (
              <div className="flex h-full flex-col items-center justify-center gap-1 text-[var(--ink-muted)]">
                {book.cover_page_id ? <><Layers className="h-6 w-6 opacity-60" /><span>封面加载失败</span></> : '暂无封面'}
              </div>
            )}
          </div>
          <div className="flex flex-1 flex-col justify-between gap-2">
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-bold text-[var(--ink)]">{book.chinese_title || book.title}</h2>
                <Badge tone="accent">{book.page_count} 页</Badge>
                {chapters.length > 0 && <Badge tone="neutral">{chapters.length} 章节</Badge>}
              </div>
              {book.description && <p className="text-[var(--ink-secondary)]">{book.description}</p>}
              {book.chinese_title && <p className="truncate" title={book.title}>原名 · {book.title}</p>}
              <p className="truncate text-[var(--ink-muted)]" title={book.source_path}>来源：{book.source_path}</p>
              {book.tags.length > 0 && (
                <div className="flex flex-wrap gap-1 pt-0.5">
                  {book.tags.map((t) => (
                    <span key={t.id} className="inline-flex items-center gap-1 rounded-full border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5">
                      <span className="h-2 w-2 rounded-full" style={{ backgroundColor: t.color }} />
                      {t.name}
                    </span>
                  ))}
                </div>
              )}
            </div>
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="primary" onClick={() => { onClose(); onOpenWorkbench(book.id); }}><Sparkles className="h-3.5 w-3.5" />整书工作台</Button>
              <Button size="sm" variant="outline" onClick={() => { onClose(); onOpenReader(book.id); }}><BookOpen className="h-3.5 w-3.5" />整书阅读</Button>
              <Button size="sm" variant="outline" onClick={() => onEditBook(book)}><Pencil className="h-3.5 w-3.5" />编辑信息</Button>
              <Button size="sm" variant="outline" onClick={() => onExportBook(book)}><Download className="h-3.5 w-3.5" />整书导出</Button>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => setRelocateTarget({ bookId: book.id, bookTitle: book.chinese_title || book.title, chapterId: null, sourceType: book.source_type, oldPath: book.source_path })}><FolderSearch className="h-3.5 w-3.5" />重定位</Button>
              <TitleButton books={[book]} refresh={onRefreshBooks} disabled={busy} />
              <SplitFolderButton {...{ book, chapters, busy, setBusy, loadChapters, onRefreshBooks, onNotify }} />
              {(isArchive(book.source_type) || chapters.some((chapter) => isArchive(chapter.source_type))) && (
                <Button size="sm" variant="outline" disabled={busy} onClick={() => setOrderOpen(true)}>检查页序</Button>
              )}
            </div>
          </div>
        </div>

        <div className="space-y-2.5 border-t border-[var(--border)] pt-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-sm font-semibold text-[var(--ink)]">章节列表（支持混源导入、批量扫多话与拖拽追加）</span>
            <div className="flex flex-wrap items-center gap-1.5">
              <ChapterBatchTools {...{ book, chapters, busy, loadChapters, onRefreshBooks, onNotify }} />
              <Button size="sm" variant="primary" disabled={busy} onClick={() => setAdding((v) => !v)}>
                <Plus className="h-3.5 w-3.5" />添加单章
              </Button>
            </div>
          </div>

          {adding && (
            <div className="space-y-2 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-3">
              <Input value={newTitle} onChange={(e) => setNewTitle(e.target.value)} placeholder={`章节标题（留空默认取文件夹/文件名，如 第 ${chapters.length + 1} 话）`} />
              <div className="flex flex-wrap gap-1.5">
                <Button size="sm" variant="outline" disabled={busy} onClick={() => void handleImportChapter('folder')}><FolderOpen className="h-3.5 w-3.5" />文件夹</Button>
                <Button size="sm" variant="outline" disabled={busy} onClick={() => void handleImportChapter('zip')}><FileArchive className="h-3.5 w-3.5" />ZIP / CBZ</Button>
                <Button size="sm" variant="outline" disabled={busy} onClick={() => void handleImportChapter('pdf')}><FileText className="h-3.5 w-3.5" />PDF</Button>
                <Button size="sm" variant="outline" disabled={busy} onClick={() => void handleImportChapter('images')}><Images className="h-3.5 w-3.5" />多图</Button>
              </div>
            </div>
          )}

          {chapters.length === 0 ? (
            <div className="rounded-lg border border-dashed border-[var(--border)] py-8 text-center text-[var(--ink-muted)]">
              {book.page_count > 0 ? '当前为单卷直接导入模式；您仍可继续「+ 添加新章节」追加后续话数。' : '暂无章节，点击右上角「+ 添加新章节」或直接将文件夹/压缩包/图片拖入书架窗口。'}
            </div>
          ) : (
            <div className="space-y-2">
              {chapters.map((ch, idx) => (
                <div key={ch.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2.5">
                  <div className="min-w-0 flex-1 basis-64 space-y-1">
                    {renamingId === ch.id ? (
                      <div className="flex items-center gap-1.5">
                        <Input className="h-7 text-xs" value={renameText} onChange={(e) => setRenameText(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') void handleRename(ch.id); }} />
                        <Button size="sm" variant="primary" disabled={busy} onClick={() => void handleRename(ch.id)}><Check className="h-3 w-3" /></Button>
                        <Button size="sm" variant="ghost" onClick={() => setRenamingId(null)}>取消</Button>
                      </div>
                    ) : (
                      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                        <span className="shrink-0 font-mono text-[var(--ink-muted)]">#{idx + 1}</span>
                        <div className="flex min-w-0 flex-1 basis-24 items-baseline gap-2">
                          <span className="shrink-0 font-semibold text-[var(--ink)]" title={ch.title}>{ch.title}</span>
                          {ch.subtitle && <span className="min-w-0 truncate text-[11px] font-normal text-[var(--ink-muted)]" title={ch.subtitle}>{ch.subtitle}</span>}
                        </div>
                        <Badge className="shrink-0 whitespace-nowrap" tone="neutral">{ch.source_type}</Badge>
                        <Badge className="shrink-0 whitespace-nowrap" tone="accent">{ch.page_count} 页</Badge>
                        <span className="shrink-0 whitespace-nowrap text-[11px] text-[var(--ink-muted)]">完成 {ch.done_count}/{ch.page_count}</span>
                        {!!ch.awaiting_translation && <Badge className="shrink-0 whitespace-nowrap" tone="neutral">待翻译 {ch.awaiting_translation}</Badge>}
                        {missingChapters.has(ch.id) && <Badge className="shrink-0 whitespace-nowrap" tone="amber">原件缺失</Badge>}
                        {ch.failed_count > 0 && <Badge className="shrink-0 whitespace-nowrap" tone="danger">失败 {ch.failed_count}</Badge>}
                      </div>
                    )}
                    <p className="truncate text-[11px] text-[var(--ink-muted)]" title={ch.source_path}>{ch.source_path}</p>
                  </div>
                  <div className="flex flex-wrap items-center gap-1">
                    <Button size="sm" variant="outline" disabled={ch.first_page_index == null} onClick={() => { onClose(); onOpenWorkbench(book.id, ch.first_page_index ?? 0); }}>
                      <Sparkles className="h-3 w-3" />工作台
                    </Button>
                    <Button size="sm" variant="outline" disabled={ch.first_page_index == null} onClick={() => { onClose(); onOpenReader(book.id, ch.first_page_index ?? 0); }}>
                      <BookOpen className="h-3 w-3" />阅读
                    </Button>
                    <Button size="icon" variant="ghost" disabled={busy} onClick={() => setRelocateTarget({ bookId: book.id, bookTitle: book.chinese_title || book.title, chapterId: ch.id, chapterTitle: ch.title, sourceType: ch.source_type, oldPath: ch.source_path })} title="重新定位该章原文件"><FolderSearch className="h-3.5 w-3.5" /></Button>
                    <Button size="icon" variant="ghost" disabled={busy} onClick={() => { setRenamingId(ch.id); setRenameText(ch.title); }} title="重命名"><Pencil className="h-3.5 w-3.5" /></Button>
                    <Button size="icon" variant="ghost" disabled={busy || idx === 0} onClick={() => void handleMove(idx, -1)} title="上移"><ArrowUp className="h-3.5 w-3.5" /></Button>
                    <Button size="icon" variant="ghost" disabled={busy || idx === chapters.length - 1} onClick={() => void handleMove(idx, 1)} title="下移"><ArrowDown className="h-3.5 w-3.5" /></Button>
                    <Button size="icon" variant="ghost" disabled={busy} onClick={() => setPendingDelete(ch)} title="删除章节"><Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" /></Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
      {orderOpen && (
        <ArchiveOrderDialog key={book.id} bookId={book.id} onClose={() => setOrderOpen(false)}
          onApplied={async (moved) => { await loadChapters(book.id); onNotify('info', `已修正 ${moved} 页的顺序`); }} />
      )}
      <ConfirmDialog open={pendingDelete !== null} title="删除章节" confirmLabel="删除" destructive
        description={pendingDelete ? `将删除章节「${pendingDelete.title}」共 ${pendingDelete.page_count} 页的译文、排版与擦除底图，磁盘原文件不受影响，此操作不可撤销。` : ''}
        onConfirm={() => void handleDeleteChapter()} onCancel={() => setPendingDelete(null)} />
    </dialog>
  );
}
