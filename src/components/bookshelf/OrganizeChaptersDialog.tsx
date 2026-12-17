import { useEffect, useRef, useState } from 'react';
import { ArrowRight, Loader2, Wand2, X } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { formatChapterTitleByKind } from '@/lib/chapterTitleFormat';
import { waitForReadingSaves } from '@/lib/readingSaves';
import { api } from '@/lib/tauri';
import type { ChapterKind, OrganizeChapterPreview } from '@/lib/tauri_bookshelf';

interface OrganizeChaptersDialogProps {
  bookId: string;
  bookTitle: string;
  onClose: () => void;
  onApplied: (count: number) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

interface EditableOrganizeRow extends OrganizeChapterPreview {
  title: string;
}

export function OrganizeChaptersDialog(props: OrganizeChaptersDialogProps) {
  const { bookId, bookTitle, onClose, onApplied, onNotify } = props;
  const ref = useRef<HTMLDialogElement>(null);
  const [rows, setRows] = useState<EditableOrganizeRow[]>([]);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [reorder, setReorder] = useState(true);

  useEffect(() => {
    const el = ref.current;
    if (el && !el.open) {
      if (typeof el.showModal === 'function') el.showModal();
      else el.setAttribute('open', '');
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    api.previewOrganizeBookChapters(bookId)
      .then((list) => {
        if (!cancelled) setRows(list.map((r) => ({ ...r, title: r.suggested_title })));
      })
      .catch((err) => {
        if (!cancelled) onNotify('error', String(err));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => { cancelled = true; };
  }, [bookId, onNotify]);

  const handleKindChange = (idx: number, nextKind: ChapterKind) => {
    setRows((cur) => cur.map((r, i) => {
      if (i !== idx) return r;
      const title = formatChapterTitleByKind(nextKind, r.volume, r.main_num, r.sub_num, r.current_title);
      return { ...r, kind: nextKind, title };
    }));
  };

  const handleApply = async () => {
    if (rows.length === 0) return;
    setSaving(true);
    try {
      await waitForReadingSaves(bookId);
      const updated = await api.applyOrganizeBookChapters(
        bookId,
        rows.map((r) => ({ chapter_id: r.chapter_id, title: r.title.trim() || r.current_title })),
        reorder,
      );
      await onApplied(updated);
      onClose();
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current && !saving) onClose(); }}
      className="m-auto w-full max-w-4xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/50"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="min-w-0">
          <div className="flex items-center gap-1.5 text-sm font-semibold">
            <Wand2 className="h-4 w-4 text-[var(--accent)]" />
            智能整理章节命名与排序 · {bookTitle}
          </div>
          <p className="text-[11px] text-[var(--ink-muted)]">仅更新软件内的章节标题与顺序，绝不修改硬盘原始文件夹或图片；副标题仅做辅助显示，不拼接在话数后</p>
        </div>
        <Button size="icon" variant="ghost" disabled={saving} onClick={onClose} aria-label="关闭"><X className="h-4 w-4" /></Button>
      </div>

      <div className="space-y-3 p-5 text-xs">
        <div className="max-h-[52vh] overflow-y-auto rounded-lg border border-[var(--border)]">
          {loading ? (
            <div className="flex items-center justify-center gap-2 py-10 text-[var(--ink-muted)]">
              <Loader2 className="h-4 w-4 animate-spin" />正在分析现有章节...
            </div>
          ) : rows.length === 0 ? (
            <div className="py-10 text-center text-[var(--ink-muted)]">暂无可整理章节</div>
          ) : (
            <div className="divide-y divide-[var(--border)]">
              {rows.map((r, idx) => (
                <div key={r.chapter_id} className="flex flex-wrap items-center gap-2 px-3 py-2">
                  <span className="w-16 shrink-0 font-mono text-[11px] text-[var(--ink-muted)]">
                    #{r.from_order + 1}{r.from_order !== r.to_order ? ` → #${r.to_order + 1}` : ''}
                  </span>
                  <span className="w-36 truncate text-[var(--ink-secondary)]" title={r.current_title}>{r.current_title}</span>
                  <ArrowRight className="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
                  <Select
                    aria-label={`整理类型 ${r.current_title}`}
                    className="h-7 w-20 text-xs"
                    disabled={saving}
                    value={r.kind}
                    onChange={(e) => handleKindChange(idx, e.target.value as ChapterKind)}
                  >
                    <option value="chapter">话</option>
                    <option value="volume">卷</option>
                    <option value="extra">番外</option>
                  </Select>
                  <Input
                    aria-label={`整理标题 ${r.current_title}`}
                    className="h-7 w-44 text-xs"
                    disabled={saving}
                    value={r.title}
                    onChange={(e) => setRows((cur) => cur.map((x, i) => (i === idx ? { ...x, title: e.target.value } : x)))}
                  />
                  <div className="min-w-0 flex-1 basis-32 text-[10px] text-[var(--ink-muted)]">
                    <div className="flex items-center gap-1.5">
                      <Badge tone="neutral">{r.page_count} 页</Badge>
                      {r.subtitle && <span className="truncate">副标题：{r.subtitle}</span>}
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <label className="flex items-center gap-2 cursor-pointer text-[var(--ink-secondary)]">
            <input type="checkbox" checked={reorder} onChange={(e) => setReorder(e.target.checked)} />
            同时按卷 / 话逻辑编号重新排序（自动保护并重映射阅读进度与书签）
          </label>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="ghost" disabled={saving} onClick={onClose}>取消</Button>
            <Button size="sm" variant="primary" disabled={loading || saving || rows.length === 0} onClick={() => void handleApply()}>
              {saving ? <><Loader2 className="h-3.5 w-3.5 animate-spin" />正在应用...</> : `应用整理 (${rows.length} 章)`}
            </Button>
          </div>
        </div>
      </div>
    </dialog>
  );
}
