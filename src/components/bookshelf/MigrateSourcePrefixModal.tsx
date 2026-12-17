import { useEffect, useMemo, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { ArrowRight, FolderSync, X } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { PrefixMigrateBookPreview } from '@/lib/tauri_relocate';
import type { BookSummary } from '@/lib/types';

interface MigrateSourcePrefixModalProps {
  open: boolean;
  books: BookSummary[];
  onClose: () => void;
  onMigrated: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

function guessCommonRoot(books: BookSummary[]): string {
  for (const b of books) {
    if (!b.source_path || b.source_path.includes('://')) continue;
    const idx = Math.max(b.source_path.lastIndexOf('\\'), b.source_path.lastIndexOf('/'));
    if (idx > 2) return b.source_path.slice(0, idx);
  }
  return '';
}

export function MigrateSourcePrefixModal({
  open, books, onClose, onMigrated, onNotify,
}: MigrateSourcePrefixModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [oldPrefix, setOldPrefix] = useState('');
  const [newPrefix, setNewPrefix] = useState('');
  const [rows, setRows] = useState<PrefixMigrateBookPreview[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [scanning, setScanning] = useState(false);
  const [applying, setApplying] = useState(false);
  const [error, setError] = useState('');

  const suggestedOld = useMemo(() => guessCommonRoot(books), [books]);

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (open && !el.open) {
      el.showModal();
      setOldPrefix((cur) => cur || suggestedOld);
      setRows([]);
      setSelected([]);
      setError('');
    } else if (!open && el.open) {
      el.close();
    }
  }, [open, suggestedOld]);

  const browseDir = async (setter: (val: string) => void, title: string) => {
    const picked = await openDialog({ directory: true, multiple: false, title });
    if (typeof picked === 'string' && picked) setter(picked);
  };

  const handlePreview = async () => {
    if (!oldPrefix.trim() || !newPrefix.trim()) return;
    setScanning(true);
    setError('');
    try {
      const list = await api.previewMigrateSourcePrefix(oldPrefix.trim(), newPrefix.trim());
      setRows(list);
      setSelected(list.filter((r) => !r.conflict && (r.total_pages === 0 || r.matched_pages > 0)).map((r) => r.book_id));
      if (list.length === 0) setError('书架中没有路径以该旧前缀开头的书籍。');
    } catch (err) {
      setRows([]);
      setSelected([]);
      setError(String(err));
    } finally {
      setScanning(false);
    }
  };

  const toggleBook = (id: string) => {
    setSelected((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));
  };

  const handleApply = async () => {
    if (!selected.length || applying) return;
    setApplying(true);
    setError('');
    try {
      const res = await api.applyMigrateSourcePrefix(oldPrefix.trim(), newPrefix.trim(), selected);
      await onMigrated();
      onNotify(
        'info',
        `已完成批量路径迁移：更新 ${res.updated_books} 本书、${res.updated_chapters} 个章节（译文与擦除缓存完好）`,
      );
      onClose();
    } catch (err) {
      const msg = String(err);
      setError(msg);
      onNotify('error', msg);
    } finally {
      setApplying(false);
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      onClick={(e) => { if (e.target === dialogRef.current && !applying) onClose(); }}
      className="m-auto w-[calc(100%_-_2rem)] max-w-2xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <FolderSync className="h-4 w-4 text-[var(--accent)]" />
          批量迁移原文件根路径（整盘搬家 / 换盘符）
        </div>
        <Button size="icon" variant="ghost" disabled={applying} onClick={onClose} aria-label="关闭">
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="max-h-[75vh] space-y-3.5 overflow-y-auto p-5 text-xs">
        <p className="text-[var(--ink-muted)]">
          将漫画库整体移动到新磁盘或新目录后，在此按路径前缀一键预览文件匹配率并无损重连，不改动磁盘原文件、不丢失译文和擦除底图。
        </p>

        <div className="grid gap-2.5 sm:grid-cols-2">
          <div className="space-y-1">
            <span className="font-medium text-[var(--ink-secondary)]">旧根路径（原位置）</span>
            <div className="flex gap-1.5">
              <Input value={oldPrefix} onChange={(e) => setOldPrefix(e.target.value)} placeholder="如 H:\漫画" className="text-xs" />
              <Button size="sm" variant="outline" disabled={scanning || applying} onClick={() => void browseDir(setOldPrefix, '选择旧根目录')}>选目录</Button>
            </div>
          </div>
          <div className="space-y-1">
            <span className="font-medium text-[var(--ink-secondary)]">新根路径（移动后位置）</span>
            <div className="flex gap-1.5">
              <Input value={newPrefix} onChange={(e) => setNewPrefix(e.target.value)} placeholder="如 I:\漫画库" className="text-xs" />
              <Button size="sm" variant="outline" disabled={scanning || applying} onClick={() => void browseDir(setNewPrefix, '选择新根目录')}>选目录</Button>
            </div>
          </div>
        </div>

        <div className="flex items-center justify-between">
          <span className="text-[11px] text-[var(--ink-muted)]">严格按路径分隔符边界匹配（不会把 `H:\漫画` 误匹配到 `H:\漫画2`）</span>
          <Button size="sm" variant="secondary" disabled={scanning || applying || !oldPrefix.trim() || !newPrefix.trim()} onClick={() => void handlePreview()}>
            {scanning ? '正在核对磁盘文件…' : '扫描并预览匹配率'}
          </Button>
        </div>

        {error && (
          <div className="rounded-lg border border-red-300 bg-[var(--danger-soft)] px-3 py-2 text-[var(--danger)]">{error}</div>
        )}

        {rows.length > 0 && (
          <div className="space-y-2">
            <div className="text-[var(--ink-secondary)]">共命中 {rows.length} 本书，已勾选 {selected.length} 本：</div>
            <div className="max-h-64 space-y-1.5 overflow-y-auto pr-1">
              {rows.map((r) => (
                <label
                  key={r.book_id}
                  className={`flex items-start gap-2.5 rounded-lg border p-2.5 ${r.conflict ? 'border-red-300 bg-[var(--danger-soft)]/50 opacity-80' : 'border-[var(--border)] bg-[var(--bg)] cursor-pointer'}`}
                >
                  <input
                    type="checkbox"
                    className="mt-0.5"
                    disabled={r.conflict || applying}
                    checked={selected.includes(r.book_id)}
                    onChange={() => toggleBook(r.book_id)}
                  />
                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-semibold text-[var(--ink)]">{r.title}</span>
                      {r.conflict ? (
                        <Badge tone="danger">路径冲突</Badge>
                      ) : r.missing_pages === 0 ? (
                        <Badge tone="success">匹配 {r.matched_pages}/{r.total_pages} 页</Badge>
                      ) : (
                        <Badge tone="amber">匹配 {r.matched_pages}/{r.total_pages} 页（缺 {r.missing_pages}）</Badge>
                      )}
                      {r.affected_chapters > 0 && <span className="text-[11px] text-[var(--ink-muted)]">{r.affected_chapters} 章</span>}
                    </div>
                    <div className="flex items-center gap-1 truncate font-mono text-[11px] text-[var(--ink-muted)]" title={`${r.old_path} -> ${r.new_path}`}>
                      <span className="truncate">{r.old_path}</span>
                      <ArrowRight className="h-3 w-3 shrink-0" />
                      <span className="truncate text-[var(--ink-secondary)]">{r.new_path}</span>
                    </div>
                  </div>
                </label>
              ))}
            </div>
          </div>
        )}
      </div>

      <div className="flex justify-end gap-2 border-t border-[var(--border)] px-5 py-3">
        <Button size="sm" variant="outline" disabled={applying} onClick={onClose}>关闭</Button>
        <Button size="sm" variant="primary" disabled={!selected.length || applying} onClick={() => void handleApply()}>
          {applying ? '正在迁移…' : `确认迁移选中书籍 (${selected.length})`}
        </Button>
      </div>
    </dialog>
  );
}
