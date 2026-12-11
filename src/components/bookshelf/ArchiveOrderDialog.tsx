import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { waitForReadingSaves } from '@/lib/readingSaves';
import { api, nmPageRawUrl } from '@/lib/tauri';
import type { ArchiveOrderSection } from '@/lib/tauri_bookshelf';

const STATUS_LABEL = {
  unchanged: '顺序一致',
  suggested: '可预览修正',
  review: '请人工核对',
  blocked: '无法修正',
};
const PAGE_SIZE = 12;

interface ArchiveOrderDialogProps {
  bookId: string;
  onClose: () => void;
  onApplied: (moved: number) => Promise<void>;
}

export function ArchiveOrderDialog({ bookId, onClose, onApplied }: ArchiveOrderDialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const busy = useRef(false);
  const [phase, setPhase] = useState<'checking' | 'applying' | null>('checking');
  const [sections, setSections] = useState<ArchiveOrderSection[]>([]);
  const [current, setCurrent] = useState(0);
  const [token, setToken] = useState('');
  const [offset, setOffset] = useState(0);
  const [error, setError] = useState('');

  const load = useCallback(async () => {
    setToken('');
    const results = await api.previewArchiveOrder(bookId);
    const index = Math.max(0, results.findIndex((section) => section.choices.length > 0));
    setSections(results);
    setCurrent(index);
    setOffset(0);
    const section = results[index];
    setToken(section?.status === 'suggested' ? section.choices[0].token : '');
  }, [bookId]);

  const check = useCallback(async () => {
    if (busy.current) return;
    busy.current = true;
    setPhase('checking');
    setError('');
    try {
      await load();
    } catch (err) {
      setError(String(err));
    } finally {
      busy.current = false;
      setPhase(null);
    }
  }, [load]);

  useEffect(() => {
    if (!dialog.current?.open) dialog.current?.showModal();
    void check();
  }, [check]);

  const section = sections[current];
  const choice = section?.choices.find((item) => item.token === token);
  const apply = async () => {
    if (!section || !choice || busy.current) return;
    busy.current = true;
    setPhase('applying');
    setError('');
    try {
      await waitForReadingSaves(bookId);
      const moved = await api.applyArchiveOrder(bookId, section.chapter_id, choice.token);
      await onApplied(moved);
      await load();
    } catch (err) {
      setToken('');
      setError(String(err));
    } finally {
      busy.current = false;
      setPhase(null);
    }
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      onCancel={(event) => { event.preventDefault(); if (phase !== 'applying') onClose(); }}
      className="m-auto w-[calc(100%-2rem)] max-w-2xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-xl backdrop:bg-slate-950/45"
    >
      <div className="border-b border-[var(--border)] px-5 py-4">
        <h2 id={titleId} className="text-base font-semibold">检查压缩包页序</h2>
      </div>
      <div className="max-h-[65vh] space-y-3 overflow-auto px-5 py-4 text-sm">
        {phase === 'checking' && <p role="status">正在比对压缩包条目和已导入的页序…</p>}
        {phase === 'applying' && <p role="status">正在核对预览并保存页序…</p>}
        {error && <p role="alert" className="text-[var(--danger)]">{error}</p>}
        {!phase && !error && !sections.length && <p>这本书没有可检查的压缩包页面。</p>}
        {section && (
          <>
            <label className="flex flex-wrap items-center gap-2">
              <span>来源</span>
              <Select value={current} disabled={!!phase} onChange={(event) => {
                const index = Number(event.target.value);
                setCurrent(index);
                setOffset(0);
                const next = sections[index];
                setToken(next.status === 'suggested' ? next.choices[0].token : '');
              }}>
                {sections.map((item, index) => (
                  <option key={item.chapter_id ?? 'whole-book'} value={index}>{item.title} · {STATUS_LABEL[item.status]}</option>
                ))}
              </Select>
            </label>
            {section.message && <p className="text-[var(--ink-secondary)]">{section.message}</p>}
            {section.choices.length > 0 && (
              <label className="flex flex-wrap items-center gap-2">
                <span>拟用页序</span>
                <Select value={token} disabled={!!phase} onChange={(event) => { setToken(event.target.value); setOffset(0); }}>
                  <option value="">选择一个顺序预览</option>
                  {section.choices.map((item) => (
                    <option key={item.token} value={item.token}>{item.label} · 移动 {item.moves.length} 页</option>
                  ))}
                </Select>
              </label>
            )}
          </>
        )}
        {choice && (
          <>
            <p className="text-xs text-[var(--ink-muted)]">请核对移动的页面。译文、精修和打点会保留在原来的页面上。</p>
            <ul className="grid gap-2 sm:grid-cols-2">
              {choice.moves.slice(offset, offset + PAGE_SIZE).map((move) => (
                <li key={move.page_id} className="flex min-w-0 items-center gap-3 rounded-lg border border-[var(--border)] p-2">
                  <div className="flex h-14 w-10 shrink-0 items-center justify-center bg-[var(--surface-muted)] text-xs">
                    {move.is_trashed ? '隐藏' : <img src={nmPageRawUrl(move.page_id)} alt="" loading="lazy" className="max-h-full max-w-full object-contain" />}
                  </div>
                  <div className="min-w-0">
                    <div className="font-medium">第 {move.from + 1} 页 → 第 {move.to + 1} 页</div>
                    <div className="truncate text-xs text-[var(--ink-muted)]" title={move.original_name}>{move.sort_name}</div>
                  </div>
                </li>
              ))}
            </ul>
            {choice.moves.length > PAGE_SIZE && (
              <div className="flex items-center justify-between text-xs">
                <Button size="sm" variant="outline" disabled={offset === 0} onClick={() => setOffset(offset - PAGE_SIZE)}>上一组</Button>
                <span>{offset + 1}–{Math.min(offset + PAGE_SIZE, choice.moves.length)} / {choice.moves.length} 页</span>
                <Button size="sm" variant="outline" disabled={offset + PAGE_SIZE >= choice.moves.length} onClick={() => setOffset(offset + PAGE_SIZE)}>下一组</Button>
              </div>
            )}
          </>
        )}
      </div>
      <div className="flex flex-wrap justify-end gap-2 border-t border-[var(--border)] px-5 py-3">
        <Button size="sm" variant="outline" disabled={!!phase} onClick={() => void check()}>重新检查</Button>
        <Button size="sm" variant="outline" disabled={phase === 'applying'} onClick={onClose}>关闭</Button>
        <Button size="sm" variant="primary" disabled={!!phase || !choice} onClick={() => void apply()}>确认修正页序</Button>
      </div>
    </dialog>
  );
}
