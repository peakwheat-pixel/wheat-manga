import { useEffect, useRef, useState } from 'react';
import { Pencil, Plus, Tag, Trash2, X } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { TagItem } from '@/lib/types';

interface TagManagerModalProps {
  open: boolean;
  tags: TagItem[];
  onClose: () => void;
  onChanged: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

const PRESET_COLORS = ['#2563eb', '#16a34a', '#dc2626', '#d97706', '#7c3aed', '#0891b2', '#db2777', '#64748b'];

export function TagManagerModal({ open, tags, onClose, onChanged, onNotify }: TagManagerModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [color, setColor] = useState(PRESET_COLORS[0]);
  const [busy, setBusy] = useState(false);
  const [pendingDelete, setPendingDelete] = useState<TagItem | null>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  }, [open]);

  const resetForm = () => {
    setEditingId(null);
    setName('');
    setColor(PRESET_COLORS[0]);
  };

  const handleSave = async () => {
    const clean = name.trim();
    if (!clean) {
      onNotify('error', '请输入标签名称');
      return;
    }
    setBusy(true);
    try {
      await api.upsertTag(editingId, clean, color);
      resetForm();
      await onChanged();
      onNotify('info', editingId ? `已更新标签「${clean}」` : `已新建标签「${clean}」`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async () => {
    const tag = pendingDelete;
    setPendingDelete(null);
    if (!tag) return;
    setBusy(true);
    try {
      await api.deleteTag(tag.id);
      if (editingId === tag.id) resetForm();
      await onChanged();
      onNotify('info', `已删除标签「${tag.name}」`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current) onClose(); }}
      className="m-auto w-full max-w-lg rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <Tag className="h-4 w-4 text-[var(--accent)]" />
          管理书架标签
        </div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label="关闭">
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="space-y-4 p-5 text-xs">
        <div className="space-y-2.5 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3">
          <div className="flex items-center gap-2">
            <Input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={editingId ? '修改标签名称...' : '输入新标签名称（如：日漫 / 连载中 / 已精修）'}
              onKeyDown={(e) => { if (e.key === 'Enter') void handleSave(); }}
            />
            <input
              type="color"
              value={color}
              onChange={(e) => setColor(e.target.value)}
              className="h-9 w-11 shrink-0 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
              title="选择标签颜色"
            />
            <Button size="sm" variant="primary" disabled={busy} onClick={() => void handleSave()}>
              <Plus className="h-3.5 w-3.5" />
              {editingId ? '保存' : '添加'}
            </Button>
            {editingId && (
              <Button size="sm" variant="ghost" onClick={resetForm}>取消</Button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-[var(--ink-muted)]">预设色板：</span>
            {PRESET_COLORS.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => setColor(c)}
                style={{ backgroundColor: c }}
                className={`h-4 w-4 rounded-full cursor-pointer ${color === c ? 'ring-2 ring-offset-1 ring-[var(--ink)]' : ''}`}
                title={c}
              />
            ))}
          </div>
        </div>

        <div className="max-h-64 space-y-1.5 overflow-y-auto">
          {tags.length === 0 ? (
            <p className="py-6 text-center text-[var(--ink-muted)]">暂无标签，可在上方快速创建。</p>
          ) : (
            tags.map((t) => (
              <div key={t.id} className="flex items-center justify-between rounded-lg border border-[var(--border)] bg-[var(--bg)] px-3 py-2">
                <div className="flex items-center gap-2">
                  <span className="h-3 w-3 rounded-full" style={{ backgroundColor: t.color }} />
                  <span className="font-medium text-[var(--ink)]">{t.name}</span>
                </div>
                <div className="flex items-center gap-1">
                  <Button
                    size="icon"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => { setEditingId(t.id); setName(t.name); setColor(t.color); }}
                    title="编辑标签"
                  >
                    <Pencil className="h-3.5 w-3.5" />
                  </Button>
                  <Button size="icon" variant="ghost" disabled={busy} onClick={() => setPendingDelete(t)} title="删除标签">
                    <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                  </Button>
                </div>
              </div>
            ))
          )}
        </div>
      </div>
      <ConfirmDialog
        open={pendingDelete !== null}
        title="删除标签"
        description={pendingDelete ? `将删除标签「${pendingDelete.name}」，并解除所有书籍与该标签的关联，此操作不可撤销。` : ''}
        confirmLabel="删除"
        destructive
        onConfirm={() => void handleDelete()}
        onCancel={() => setPendingDelete(null)}
      />
    </dialog>
  );
}
