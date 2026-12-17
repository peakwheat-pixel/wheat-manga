import { useEffect, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { BookPlus, FileArchive, FileText, FolderOpen, Images, X } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { BookSummary, LanguageHint, SfxPolicy, TagItem } from '@/lib/types';

export type BookFormMode =
  | { kind: 'create' }
  | { kind: 'edit'; book: BookSummary }
  | { kind: 'promote'; book: BookSummary };

interface BookFormModalProps {
  mode: BookFormMode | null;
  tags: TagItem[];
  onClose: () => void;
  onSaved: (book: BookSummary) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

type ChapterSourcePick = {
  sourceType: 'folder' | 'zip' | 'cbz' | 'pdf' | 'images';
  paths: string[];
  label: string;
};

export function BookFormModal({ mode, tags, onClose, onSaved, onNotify }: BookFormModalProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const [title, setTitle] = useState('');
  const [lang, setLang] = useState<LanguageHint>('auto');
  const [sfx, setSfx] = useState<SfxPolicy>('skip');
  const [desc, setDesc] = useState('');
  const [tagIds, setTagIds] = useState<string[]>([]);
  const [chTitle, setChTitle] = useState('第 1 话');
  const [chPick, setChPick] = useState<ChapterSourcePick | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (mode && !el.open) el.showModal();
    if (!mode && el.open) el.close();
  }, [mode]);

  useEffect(() => {
    if (!mode) return;
    if (mode.kind === 'create') {
      setTitle('');
      setLang('auto');
      setSfx('skip');
      setDesc('');
      setTagIds([]);
      setChTitle('第 1 话');
      setChPick(null);
    } else if (mode.kind === 'edit') {
      setTitle(mode.book.title);
      setLang(mode.book.language_hint);
      setSfx(mode.book.sfx_policy);
      setDesc(mode.book.description);
      setTagIds(mode.book.tags.map((t) => t.id));
      setChPick(null);
    } else {
      setTitle('');
      setLang(mode.book.language_hint);
      setSfx(mode.book.sfx_policy);
      setDesc('');
      setTagIds([]);
      setChPick(null);
    }
  }, [mode]);

  const toggleTag = (id: string) => {
    setTagIds((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));
  };

  const pickFirstChapter = async (sourceType: ChapterSourcePick['sourceType']) => {
    if (sourceType === 'folder') {
      const p = await openDialog({ directory: true, multiple: false, title: '选择第 1 话文件夹' });
      if (typeof p === 'string') setChPick({ sourceType: 'folder', paths: [p], label: p });
    } else if (sourceType === 'zip') {
      const p = await openDialog({ multiple: false, title: '选择 ZIP / CBZ 归档', filters: [{ name: '漫画包', extensions: ['zip', 'cbz'] }] });
      if (typeof p === 'string') setChPick({ sourceType: p.toLowerCase().endsWith('.cbz') ? 'cbz' : 'zip', paths: [p], label: p });
    } else if (sourceType === 'pdf') {
      const p = await openDialog({ multiple: false, title: '选择 PDF 文件', filters: [{ name: 'PDF', extensions: ['pdf'] }] });
      if (typeof p === 'string') setChPick({ sourceType: 'pdf', paths: [p], label: p });
    } else {
      const ps = await openDialog({ multiple: true, title: '选择多张图片', filters: [{ name: '图片', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'avif', 'jxl'] }] });
      if (Array.isArray(ps) && ps.length > 0) setChPick({ sourceType: 'images', paths: ps, label: `已选 ${ps.length} 张图片` });
    }
  };

  const handleSubmit = async () => {
    if (!mode) return;
    const cleanTitle = title.trim();
    if (!cleanTitle) {
      onNotify('error', '请输入书名');
      return;
    }
    setBusy(true);
    try {
      let saved: BookSummary;
      let shelfRefreshed = false;
      if (mode.kind === 'create') {
        saved = await api.createBook(cleanTitle, lang, sfx, desc, tagIds);
        // 书已经建好，先让书架看到它：后面导入首章失败时，不会出现「书架里没有、重试又建一本」的局面
        await onSaved(saved);
        shelfRefreshed = true;
        if (chPick) {
          try {
            await api.importChapterToBook(saved.id, chTitle.trim() || '第 1 话', chPick.sourceType, chPick.paths);
          } catch (importErr) {
            onClose();
            onNotify('error', `书籍《${cleanTitle}》已创建，但章节导入失败：${String(importErr)}`);
            return;
          }
        }
        onNotify('info', chPick ? `已创建书籍《${cleanTitle}》并导入第 1 话` : `已创建空书籍《${cleanTitle}》`);
      } else if (mode.kind === 'edit') {
        saved = await api.updateBookMeta(mode.book.id, cleanTitle, lang, sfx, desc, tagIds, mode.book.cover_page_id);
        onNotify('info', `已更新《${cleanTitle}》信息`);
      } else {
        saved = await api.promoteQuickWorkspace(cleanTitle, lang, sfx, tagIds);
        onNotify('info', `已将快速工作区转存为书籍《${cleanTitle}》`);
      }
      if (!shelfRefreshed) await onSaved(saved);
      onClose();
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const heading = mode?.kind === 'edit' ? '编辑书籍信息' : mode?.kind === 'promote' ? '转存快速翻译区到书架' : '新建书籍';

  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current) onClose(); }}
      className="m-auto w-full max-w-lg rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <BookPlus className="h-4 w-4 text-[var(--accent)]" />
          {heading}
        </div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label="关闭"><X className="h-4 w-4" /></Button>
      </div>

      <div className="space-y-3.5 p-5 text-xs">
        <label className="block space-y-1">
          <span className="font-medium text-[var(--ink-secondary)]">书名</span>
          <Input value={title} onChange={(e) => setTitle(e.target.value)} placeholder="输入漫画书名..." />
        </label>

        <div className="grid grid-cols-2 gap-3">
          <label className="space-y-1">
            <span className="font-medium text-[var(--ink-secondary)]">默认识别语言</span>
            <Select value={lang} onChange={(e) => setLang(e.target.value as LanguageHint)}>
              <option value="auto">自动识别</option>
              <option value="ja">日语</option>
              <option value="ko">韩语</option>
              <option value="en">英语</option>
            </Select>
          </label>
          <label className="space-y-1">
            <span className="font-medium text-[var(--ink-secondary)]">拟声词策略</span>
            <Select value={sfx} onChange={(e) => setSfx(e.target.value as SfxPolicy)}>
              <option value="skip">默认跳过</option>
              <option value="translate">一并翻译</option>
            </Select>
          </label>
        </div>

        {mode?.kind !== 'promote' && (
          <label className="block space-y-1">
            <span className="font-medium text-[var(--ink-secondary)]">备注 / 简介（可选）</span>
            <textarea
              rows={2}
              value={desc}
              onChange={(e) => setDesc(e.target.value)}
              placeholder="作者、来源或翻译备注..."
              className="w-full rounded-md border border-[var(--border)] bg-[var(--bg)] p-2 text-xs text-[var(--ink)]"
            />
          </label>
        )}

        <div className="space-y-1.5">
          <span className="font-medium text-[var(--ink-secondary)]">标签（可多选）</span>
          {tags.length === 0 ? (
            <p className="text-[var(--ink-muted)]">暂无标签，可在书架顶栏「管理标签」创建。</p>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {tags.map((t) => {
                const selected = tagIds.includes(t.id);
                return (
                  <button
                    key={t.id}
                    type="button"
                    onClick={() => toggleTag(t.id)}
                    className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 transition-colors cursor-pointer ${
                      selected ? 'border-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'border-[var(--border)] bg-[var(--bg)] text-[var(--ink-secondary)]'
                    }`}
                  >
                    <span className="h-2 w-2 rounded-full" style={{ backgroundColor: t.color }} />
                    {t.name}
                  </button>
                );
              })}
            </div>
          )}
        </div>

        {mode?.kind === 'create' && (
          <div className="space-y-2 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-3">
            <div className="flex items-center justify-between">
              <span className="font-medium text-[var(--ink-secondary)]">顺手导入第 1 话（可选，不选则创建空书）</span>
              {chPick && (
                <button type="button" onClick={() => setChPick(null)} className="text-[var(--danger)] hover:underline cursor-pointer">清除</button>
              )}
            </div>
            <Input value={chTitle} onChange={(e) => setChTitle(e.target.value)} placeholder="章节标题（默认：第 1 话）" />
            <div className="flex flex-wrap gap-1.5">
              <Button size="sm" variant="outline" onClick={() => void pickFirstChapter('folder')}><FolderOpen className="h-3.5 w-3.5" />文件夹</Button>
              <Button size="sm" variant="outline" onClick={() => void pickFirstChapter('zip')}><FileArchive className="h-3.5 w-3.5" />ZIP / CBZ</Button>
              <Button size="sm" variant="outline" onClick={() => void pickFirstChapter('pdf')}><FileText className="h-3.5 w-3.5" />PDF</Button>
              <Button size="sm" variant="outline" onClick={() => void pickFirstChapter('images')}><Images className="h-3.5 w-3.5" />多图</Button>
            </div>
            {chPick && <p className="truncate text-[11px] text-[var(--accent)]">已选择：{chPick.label}</p>}
          </div>
        )}

        <div className="flex justify-end gap-2 border-t border-[var(--border)] pt-3">
          <Button size="sm" variant="ghost" onClick={onClose}>取消</Button>
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void handleSubmit()}>
            {busy ? '保存中...' : mode?.kind === 'edit' ? '保存修改' : mode?.kind === 'promote' ? '确认转存' : '创建书籍'}
          </Button>
        </div>
      </div>
    </dialog>
  );
}
