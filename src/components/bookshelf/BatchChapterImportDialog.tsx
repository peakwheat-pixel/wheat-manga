import { useEffect, useMemo, useRef, useState } from 'react';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { FileArchive, FolderOpen, FolderTree, Loader2, X } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { formatChapterTitleByKind } from '@/lib/chapterTitleFormat';
import { waitForReadingSaves } from '@/lib/readingSaves';
import { api } from '@/lib/tauri';
import type { BatchChapterCandidate, ChapterKind } from '@/lib/tauri_bookshelf';

interface BatchChapterImportDialogProps {
  bookId: string;
  bookTitle: string;
  onClose: () => void;
  onImported: (summary: string) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

interface EditableCandidate extends BatchChapterCandidate {
  title: string;
}

export function BatchChapterImportDialog(props: BatchChapterImportDialogProps) {
  const { bookId, bookTitle, onClose, onImported, onNotify } = props;
  const ref = useRef<HTMLDialogElement>(null);
  const [rows, setRows] = useState<EditableCandidate[]>([]);
  const [scanning, setScanning] = useState(false);
  const [importing, setImporting] = useState(false);
  const [autoSort, setAutoSort] = useState(true);

  useEffect(() => {
    const el = ref.current;
    if (el && !el.open) {
      if (typeof el.showModal === 'function') el.showModal();
      else el.setAttribute('open', '');
    }
  }, []);

  const runScan = async (paths: string[]) => {
    if (paths.length === 0) return;
    setScanning(true);
    try {
      const list = await api.scanChaptersForBook(bookId, paths);
      if (list.length === 0) {
        onNotify('error', '所选路径内未扫描到包含图片的章节文件夹或归档文件');
      }
      setRows(list.map((c) => ({ ...c, title: c.suggested_title })));
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setScanning(false);
    }
  };

  const pickRootFolder = async () => {
    const p = await openDialog({ directory: true, multiple: false, title: '选择整本漫画根目录（自动扫描所有嵌套话数）' });
    if (typeof p === 'string') await runScan([p]);
  };

  const pickMultiFolders = async () => {
    const ps = await openDialog({ directory: true, multiple: true, title: '多选要导入的章节文件夹' });
    if (Array.isArray(ps) && ps.length > 0) await runScan(ps);
    else if (typeof ps === 'string') await runScan([ps]);
  };

  const pickMultiArchives = async () => {
    const ps = await openDialog({
      multiple: true,
      title: '多选 ZIP / CBZ / PDF 章节文件',
      filters: [{ name: '漫画归档与 PDF', extensions: ['zip', 'cbz', 'pdf'] }],
    });
    if (Array.isArray(ps) && ps.length > 0) await runScan(ps);
    else if (typeof ps === 'string') await runScan([ps]);
  };

  const counts = useMemo(() => ({
    newCnt: rows.filter((r) => r.status === 'new').length,
    existsCnt: rows.filter((r) => r.status === 'exists_path').length,
    dupCnt: rows.filter((r) => r.status === 'duplicate_logical').length,
    selectedCnt: rows.filter((r) => r.selected).length,
  }), [rows]);

  const updateRow = (idx: number, patch: Partial<EditableCandidate>) => {
    setRows((cur) => cur.map((r, i) => (i === idx ? { ...r, ...patch } : r)));
  };

  const handleKindChange = (idx: number, nextKind: ChapterKind) => {
    setRows((cur) => cur.map((r, i) => {
      if (i !== idx) return r;
      const title = formatChapterTitleByKind(nextKind, r.volume, r.main_num, r.sub_num, r.display_rel);
      return { ...r, kind: nextKind, title };
    }));
  };

  const handleConfirm = async () => {
    const chosen = rows.filter((r) => r.selected);
    if (chosen.length === 0) return;
    setImporting(true);
    try {
      await waitForReadingSaves(bookId);
      const res = await api.batchImportChaptersToBook(
        bookId,
        chosen.map((r) => ({ source_type: r.source_type, source_path: r.source_path, title: r.title.trim() || r.suggested_title })),
        autoSort,
      );
      const msgParts = [`已批量导入 ${res.imported_count} 话（共 ${res.imported_pages} 页）`];
      if (res.skipped_existing > 0) msgParts.push(`跳过已存在 ${res.skipped_existing} 项`);
      if (res.failures.length > 0) msgParts.push(`失败 ${res.failures.length} 项`);
      await onImported(msgParts.join('，'));
      if (res.failures.length > 0) onNotify('error', res.failures.slice(0, 3).join('；'));
      onClose();
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setImporting(false);
    }
  };

  const busy = scanning || importing;
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current && !busy) onClose(); }}
      className="m-auto w-full max-w-4xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/50"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="min-w-0">
          <div className="text-sm font-semibold">批量导入多话 · {bookTitle}</div>
          <p className="text-[11px] text-[var(--ink-muted)]">仅建立索引与规范软件内章节名，绝不修改硬盘原文件；支持任意层级文件夹并自动区分已有与新增</p>
        </div>
        <Button size="icon" variant="ghost" disabled={busy} onClick={onClose} aria-label="关闭"><X className="h-4 w-4" /></Button>
      </div>

      <div className="space-y-3 p-5 text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void pickRootFolder()}>
            <FolderTree className="h-3.5 w-3.5" />扫描整本文件夹
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => void pickMultiFolders()}>
            <FolderOpen className="h-3.5 w-3.5" />多选多个文件夹
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => void pickMultiArchives()}>
            <FileArchive className="h-3.5 w-3.5" />多选 ZIP / CBZ / PDF
          </Button>
          {scanning && <span className="inline-flex items-center gap-1 text-[var(--ink-muted)]"><Loader2 className="h-3.5 w-3.5 animate-spin" />正在扫描目录与去重...</span>}
        </div>

        {rows.length > 0 && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] px-3 py-2">
            <div className="flex flex-wrap items-center gap-2">
              <Badge tone="success">新增 {counts.newCnt}</Badge>
              <Badge tone="neutral">已存在 {counts.existsCnt}</Badge>
              {counts.dupCnt > 0 && <Badge tone="danger">疑似同话 {counts.dupCnt}</Badge>}
              <span className="text-[var(--ink-muted)]">已勾选 {counts.selectedCnt} / {rows.length}</span>
            </div>
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => setRows((c) => c.map((r) => ({ ...r, selected: r.status === 'new' })))}>仅选新增</Button>
              <Button size="sm" variant="ghost" onClick={() => setRows((c) => c.map((r) => ({ ...r, selected: r.status !== 'exists_path' })))}>含疑似同话</Button>
              <Button size="sm" variant="ghost" onClick={() => setRows((c) => c.map((r) => ({ ...r, selected: false })))}>清空</Button>
            </div>
          </div>
        )}

        <div className="max-h-[48vh] overflow-y-auto rounded-lg border border-[var(--border)]">
          {rows.length === 0 ? (
            <div className="py-10 text-center text-[var(--ink-muted)]">
              请选择整本漫画根目录，或多选多个章节文件夹/压缩包开始扫描
            </div>
          ) : (
            <div className="divide-y divide-[var(--border)]">
              {rows.map((r, idx) => {
                const disabled = r.status === 'exists_path';
                return (
                  <div key={r.source_path} className={`flex flex-wrap items-center gap-2 px-3 py-2 ${disabled ? 'bg-[var(--surface-muted)]/60 opacity-65' : ''}`}>
                    <input
                      type="checkbox"
                      aria-label={`选择 ${r.display_rel}`}
                      disabled={disabled || busy}
                      checked={r.selected}
                      onChange={(e) => updateRow(idx, { selected: e.target.checked })}
                    />
                    <Badge tone={r.status === 'new' ? 'success' : r.status === 'duplicate_logical' ? 'danger' : 'neutral'}>
                      {r.status === 'new' ? '新增' : r.status === 'duplicate_logical' ? '疑似同话' : '已存在'}
                    </Badge>
                    <Select
                      aria-label={`章节类型 ${r.display_rel}`}
                      className="h-7 w-20 text-xs"
                      disabled={disabled || busy}
                      value={r.kind}
                      onChange={(e) => handleKindChange(idx, e.target.value as ChapterKind)}
                    >
                      <option value="chapter">话</option>
                      <option value="volume">卷</option>
                      <option value="extra">番外</option>
                    </Select>
                    <Input
                      aria-label={`章节标题 ${r.display_rel}`}
                      className="h-7 w-44 text-xs"
                      disabled={disabled || busy}
                      value={r.title}
                      onChange={(e) => updateRow(idx, { title: e.target.value })}
                    />
                    <div className="min-w-0 flex-1 basis-40">
                      <div className="truncate font-mono text-[11px] text-[var(--ink-secondary)]" title={r.source_path}>
                        {r.display_rel}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 text-[10px] text-[var(--ink-muted)]">
                        <span>{r.page_count} 页 · {r.source_type}</span>
                        {r.subtitle && <span className="truncate">副标题：{r.subtitle}</span>}
                        {r.matched_chapter_title && <span className="text-amber-700">已有：{r.matched_chapter_title}</span>}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
          <label className="flex items-center gap-2 cursor-pointer text-[var(--ink-secondary)]">
            <input type="checkbox" checked={autoSort} onChange={(e) => setAutoSort(e.target.checked)} />
            导入后按卷 / 话逻辑编号自动插队排序（番外紧跟对应正篇或放卷尾）
          </label>
          <div className="flex items-center gap-2">
            <Button size="sm" variant="ghost" disabled={busy} onClick={onClose}>取消</Button>
            <Button size="sm" variant="primary" disabled={busy || counts.selectedCnt === 0} onClick={() => void handleConfirm()}>
              {importing ? <><Loader2 className="h-3.5 w-3.5 animate-spin" />正在导入...</> : `确认批量导入 (${counts.selectedCnt} 话)`}
            </Button>
          </div>
        </div>
      </div>
    </dialog>
  );
}
