import { useEffect, useId, useRef, useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { GlossaryTermItem, PipelineProgressEvent } from '@/lib/types';

const pending = (t: GlossaryTermItem) => /^auto(:|$)/.test(t.note?.trim() ?? '');

interface Props {
  open: boolean;
  bookId: string | null;
  providerId?: string;
  onClose: () => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
  settings?: boolean;
}

export function GlossaryModal({ open, bookId, providerId, onClose, onNotify, settings }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const title = useId();
  const [terms, setTerms] = useState<GlossaryTermItem[]>([]);
  const [editing, edit] = useState<string | null>(null);
  const [source, setSource] = useState('');
  const [target, setTarget] = useState('');
  const [keep, setKeep] = useState(false);
  const [message, report] = useState('');
  const [busy, setBusy] = useState('');
  const [automatic, setAutomatic] = useState(false);
  const [deadline, setDeadline] = useState(0);
  const [now, tick] = useState(0);
  const [refresh, reload] = useState(0);
  const visible = open || automatic;
  const seconds = Math.max(0, Math.ceil((deadline - now) / 1000));
  const activeCount = new Set(terms.filter(t => !pending(t) && (t.is_do_not_translate || t.target_term.trim())).map(t => t.source_term)).size;
  const candidates = terms.filter(t => t.book_id === bookId && pending(t));
  const reset = (term?: GlossaryTermItem) => {
    edit(term?.id ?? null);
    setSource(term?.source_term ?? '');
    setTarget(term?.target_term ?? '');
    setKeep(term?.is_do_not_translate ?? false);
  };

  useEffect(() => {
    if (settings) return;
    const receive = (event: Event) => {
      const ev = (event as CustomEvent<PipelineProgressEvent>).detail;
      if (ev.book_id !== bookId) return;
      if (ev.step_status === 'failed') {
        onNotify('error', ev.message);
        report(ev.message);
      }
      if (ev.step_status === 'review' || ev.step_status === 'pending') {
        const start = Date.now();
        tick(start);
        setDeadline(ev.step_status === 'review' ? start + 10000 : 0);
        setAutomatic(true);
        reload(n => n + 1);
        report(ev.step_status === 'review' ? '未确认的条目保留为建议，后续确认后可重译。' : ev.message);
      }
      if (ev.step_status === 'done' && visible) {
        setDeadline(0);
        report(ev.message);
      }
    };
    window.addEventListener('glossary:progress', receive);
    return () => window.removeEventListener('glossary:progress', receive);
  }, [bookId, settings, onNotify, visible]);

  useEffect(() => {
    if (!deadline || !visible) return;
    const id = window.setInterval(() => {
      tick(Date.now());
      if (Date.now() >= deadline) window.clearInterval(id);
    }, 200);
    return () => window.clearInterval(id);
  }, [deadline, visible]);

  useEffect(() => {
    if (!visible) { ref.current?.close(); return; }
    if (!ref.current?.open) ref.current?.showModal();
    let current = true;
    setTerms([]);
    void api.listGlossaryTerms(bookId ?? undefined).then(items => {
      if (current) setTerms(items);
    }, err => { if (current) report(String(err)); });
    return () => { current = false; };
  }, [visible, bookId, refresh]);

  const run = async (action: () => Promise<string>, kind = '保存') => {
    if (busy) return;
    setBusy(kind);
    report('');
    try {
      const msg = await action();
      reset();
      report(msg);
    } catch (e) {
      report(String(e));
    } finally {
      try { setTerms(await api.listGlossaryTerms(bookId ?? undefined)); }
      catch (err) { report(String(err)); }
      setBusy('');
    }
  };
  const save = () => run(async () => {
    await api.upsertGlossaryTerm({ id: editing, book_id: bookId, source_term: source.trim(),
      target_term: keep ? '' : target.trim(), is_do_not_translate: keep, note: null });
    return '已保存，后续翻译使用此规则。';
  });
  const extract = () => bookId && run(async () => {
    const next = await api.extractBookGlossary(bookId, providerId || undefined);
    const ids = new Set(terms.map(t => t.id));
    const added = next.filter(t => !ids.has(t.id) && pending(t)).length;
    return added ? '新增 ' + added + ' 条建议，请确认后使用。' : '没有新增候选，模型未找到新词或候选已存在。';
  }, '提取');

  return <dialog ref={ref} aria-labelledby={title} data-help-topic="p08"
    onCancel={e => { if (busy) e.preventDefault(); }}
    onClose={() => { reset(); setAutomatic(false); setDeadline(0); report(''); onClose(); }}
    className="m-auto w-full max-w-3xl space-y-4 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-xs text-[var(--ink)] shadow-xl">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2 id={title} className="text-base font-semibold">{bookId ? '本书' : '全局'}术语表与禁翻表</h2>
      {bookId && (busy === '提取'
        ? <Button size="sm" onClick={() => void api.cancelGlossary().catch(e => report(String(e)))}>取消提取</Button>
        : <Button size="sm" variant="primary" disabled={!!busy || seconds > 0} onClick={extract}>从已有 OCR 提取</Button>)}
    </div>
    <p className="leading-5 text-[var(--ink-secondary)]">{bookId
      ? '提取会将本书已有的 OCR 文字样本发给' + (settings ? '默认翻译供应商' : '当前翻译供应商') + '，不发送图片。建议确认后生效。本书同名规则优先于全局。'
      : '全局规则应用于所有书籍。可在每本书的术语表中单独覆盖。'}已完成的页面需重译才会变化。</p>
    {busy === '提取' ? <p role="status">正在汇总原文并等待模型返回，可以取消。</p>
      : (message || seconds > 0) && <p role="status" className="rounded bg-[var(--bg)] p-2 text-[var(--accent)]">
        {seconds > 0 ? '还剩约 ' + seconds + ' 秒，确认的条目用于本轮，超时保留其余建议。' : message}</p>}
    <fieldset disabled={!!busy} className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Input className="min-w-28 flex-1" aria-label="原文术语" placeholder="原文，如 太郎" value={source} onChange={e => setSource(e.target.value)} />
        <Input className="min-w-28 flex-1" aria-label="目标译名" placeholder={keep ? '保持原文' : '目标译名'} disabled={keep}
          value={keep ? '' : target} onChange={e => setTarget(e.target.value)} />
        <label className="flex gap-1"><input type="checkbox" checked={keep} onChange={e => setKeep(e.target.checked)} />禁翻</label>
        <Button size="sm" disabled={!source.trim() || (!keep && !target.trim())} onClick={save}>{editing ? '保存并确认' : '添加'}</Button>
        {editing && <Button size="sm" onClick={() => reset()}>取消编辑</Button>}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <span>已生效 {activeCount} 条 · 待确认 {candidates.length} 条</span>
        {!!candidates.length && bookId && <>
          <Button size="sm" variant="primary" onClick={() => run(async () => '已确认 ' + await api.confirmBookGlossary(bookId) + ' 条')}>全部确认</Button>
          <Button size="sm" onClick={() => { if (window.confirm('丢弃本书所有待确认建议？')) void run(async () => '已丢弃 ' + await api.discardBookGlossary(bookId) + ' 条'); }}>丢弃未确认</Button>
        </>}
      </div>
      <div className="max-h-72 divide-y divide-[var(--border)] overflow-y-auto rounded-lg border border-[var(--border)]">
        {!terms.length && <p className="p-4 text-center">暂无术语。填写原文和目标译名，或勾选禁翻保留原文。</p>}
        {terms.map(t => <div key={t.id} className="flex flex-wrap items-center gap-2 p-2">
          <span className="text-[var(--ink-muted)]">{t.book_id ? '本书' : '全局'}</span>
          <span className="min-w-24 flex-1 break-all">{t.source_term} → {t.is_do_not_translate ? '禁翻 · 保持原文' : t.target_term}</span>
          {pending(t) && <span className="text-amber-600">待确认</span>}
          {t.book_id === bookId && <>
            {pending(t) && <Button size="sm" onClick={() => run(async () => {
              await api.upsertGlossaryTerm({ ...t, note: null }); return '已确认此条';
            })}>确认</Button>}
            <Button size="sm" onClick={() => reset(t)}>编辑</Button>
            <Button size="sm" variant="ghost" onClick={() => {
              if (window.confirm('删除术语「' + t.source_term + '」？')) void run(async () => {
                await api.deleteGlossaryTerm(t.id); return '已删除';
              });
            }}>删除</Button>
          </>}
        </div>)}
      </div>
    </fieldset>
    <div className="flex justify-end"><Button disabled={!!busy} onClick={() => ref.current?.close()}>关闭</Button></div>
  </dialog>;
}
