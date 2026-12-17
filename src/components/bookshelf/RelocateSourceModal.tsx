import { useEffect, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { AlertTriangle, CheckCircle2, FolderSearch, X } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { RelocatePreview } from '@/lib/tauri_relocate';

export interface RelocateTarget {
  bookId: string;
  bookTitle: string;
  chapterId: string | null;
  chapterTitle?: string;
  sourceType: string;
  oldPath: string;
}

interface RelocateSourceModalProps {
  target: RelocateTarget | null;
  onClose: () => void;
  onApplied: (summary: string) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function RelocateSourceModal({ target, onClose, onApplied, onNotify }: RelocateSourceModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [newPath, setNewPath] = useState('');
  const [preview, setPreview] = useState<RelocatePreview | null>(null);
  const [loading, setLoading] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (target && !el.open) el.showModal();
    if (!target && el.open) el.close();
  }, [target]);

  useEffect(() => {
    setNewPath('');
    setPreview(null);
    setError('');
  }, [target?.bookId, target?.chapterId]);

  const runPreview = async (candidate: string) => {
    if (!target || !candidate.trim()) return;
    setLoading(true);
    setError('');
    try {
      const res = await api.previewRelocateSource(target.bookId, target.chapterId, candidate.trim());
      setPreview(res);
    } catch (err) {
      setPreview(null);
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  const handleBrowse = async () => {
    if (!target) return;
    const isZip = target.sourceType === 'zip' || target.sourceType === 'cbz';
    const isPdf = target.sourceType === 'pdf';
    const picked = isZip
      ? await openDialog({ multiple: false, title: '选择移动后的 ZIP / CBZ 文件', filters: [{ name: '漫画归档', extensions: ['zip', 'cbz'] }] })
      : isPdf
        ? await openDialog({ multiple: false, title: '选择移动后的 PDF 文件', filters: [{ name: 'PDF', extensions: ['pdf'] }] })
        : await openDialog({ directory: true, multiple: false, title: '选择移动后的原文件目录' });
    if (typeof picked !== 'string' || !picked) return;
    setNewPath(picked);
    await runPreview(picked);
  };

  const handleApply = async () => {
    if (!target || !preview || !preview.can_apply || applying) return;
    setApplying(true);
    setError('');
    try {
      const res = await api.applyRelocateSource(target.bookId, target.chapterId, newPath.trim());
      const parts = [
        res.updated_books > 0 ? `${res.updated_books} 本书` : '',
        res.updated_chapters > 0 ? `${res.updated_chapters} 章` : '',
        res.updated_pages > 0 ? `${res.updated_pages} 页散图` : '',
      ].filter(Boolean);
      await onApplied(`已无损重定位原文件路径（更新 ${parts.join('、') || '引用'}，匹配 ${preview.matched_pages}/${preview.total_pages} 页）`);
      onClose();
    } catch (err) {
      const msg = String(err);
      setError(msg);
      onNotify('error', msg);
    } finally {
      setApplying(false);
    }
  };

  if (!target) return <dialog ref={dialogRef} className="hidden" />;

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      onClick={(e) => { if (e.target === dialogRef.current && !applying) onClose(); }}
      className="m-auto w-[calc(100%_-_2rem)] max-w-xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <FolderSearch className="h-4 w-4 text-[var(--accent)]" />
          重新定位原文件 · {target.chapterTitle ? `章节「${target.chapterTitle}」` : `《${target.bookTitle}》`}
        </div>
        <Button size="icon" variant="ghost" disabled={applying} onClick={onClose} aria-label="关闭">
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="space-y-3.5 p-5 text-xs">
        <div className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3">
          <div className="text-[var(--ink-muted)]">原引用路径</div>
          <p className="mt-1 break-all font-mono text-[11px] text-[var(--ink-secondary)]">
            {preview?.old_base_path && !preview.old_base_path.includes('://')
              ? preview.old_base_path
              : !target.oldPath || target.oldPath.includes('://')
                ? '（多章节合集目录，选择新根目录后自动匹配各章子路径）'
                : target.oldPath}
          </p>
        </div>

        <div className="space-y-1.5">
          <span className="block font-medium text-[var(--ink-secondary)]">选择移动后的新位置</span>
          <div className="flex gap-2">
            <Input
              value={newPath}
              onChange={(e) => setNewPath(e.target.value)}
              placeholder="点击右侧浏览按钮，或粘贴新文件夹 / 归档路径…"
              className="flex-1 text-xs"
            />
            <Button size="sm" variant="outline" disabled={loading || applying} onClick={() => void handleBrowse()}>
              浏览…
            </Button>
            <Button size="sm" variant="secondary" disabled={loading || applying || !newPath.trim()} onClick={() => void runPreview(newPath)}>
              核对匹配
            </Button>
          </div>
        </div>

        {error && (
          <div className="rounded-lg border border-red-300 bg-[var(--danger-soft)] px-3 py-2 text-[var(--danger)]">
            {error}
          </div>
        )}

        {preview && (
          <div className="space-y-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3">
            <div className="flex flex-wrap items-center gap-2">
              {preview.missing_pages === 0 && !preview.conflict_book_title ? (
                <Badge tone="success"><CheckCircle2 className="h-3 w-3" />100% 匹配</Badge>
              ) : (
                <Badge tone="amber"><AlertTriangle className="h-3 w-3" />部分匹配</Badge>
              )}
              <span className="font-medium text-[var(--ink)]">
                匹配 {preview.matched_pages} / {preview.total_pages} 页
              </span>
              {preview.affected_chapters > 0 && (
                <span className="text-[var(--ink-muted)]">涉及 {preview.affected_chapters} 个章节</span>
              )}
            </div>
            {preview.conflict_book_title && (
              <p className="text-[var(--danger)]">冲突：该路径已被书架中的《{preview.conflict_book_title}》使用。</p>
            )}
            {preview.missing_pages > 0 && (
              <div className="text-[11px] text-amber-800">
                <div>仍有 {preview.missing_pages} 页未在新位置找到对应原图：</div>
                <ul className="mt-1 list-disc pl-4 font-mono">
                  {preview.missing_samples.map((s) => <li key={s} className="truncate">{s}</li>)}
                </ul>
              </div>
            )}
            <p className="text-[11px] text-[var(--ink-muted)]">
              仅更新数据库中的只读引用路径，所有译文、气泡框、书签与擦除底图缓存均 100% 保留。
            </p>
          </div>
        )}
      </div>

      <div className="flex justify-end gap-2 border-t border-[var(--border)] px-5 py-3">
        <Button size="sm" variant="outline" disabled={applying} onClick={onClose}>取消</Button>
        <Button
          size="sm"
          variant="primary"
          disabled={!preview?.can_apply || loading || applying}
          onClick={() => void handleApply()}
        >
          {applying ? '正在更新…' : '确认无损重定位'}
        </Button>
      </div>
    </dialog>
  );
}
