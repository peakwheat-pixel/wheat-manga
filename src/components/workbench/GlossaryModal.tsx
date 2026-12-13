import { useEffect, useId, useRef, useState } from 'react';
import { Check, CheckCheck, Plus, Sparkles, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { GlossaryTermItem } from '@/lib/types';

function isAutoPending(note: string | null): boolean {
  const t = (note ?? '').trim();
  return t === 'auto' || t.startsWith('auto:');
}

interface GlossaryModalProps {
  open: boolean;
  bookId: string;
  providerId?: string;
  onClose: () => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function GlossaryModal({
  open,
  bookId,
  providerId,
  onClose,
  onNotify,
}: GlossaryModalProps) {
  const dlgRef = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [terms, setTerms] = useState<GlossaryTermItem[]>([]);
  const [sourceTerm, setSourceTerm] = useState('');
  const [targetTerm, setTargetTerm] = useState('');
  const [doNotTranslate, setDoNotTranslate] = useState(false);
  const [busy, setBusy] = useState(false);

  const loadTerms = async () => {
    try {
      setTerms(await api.listGlossaryTerms(bookId));
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  useEffect(() => {
    const dlg = dlgRef.current;
    if (!dlg) return;
    if (open) {
      if (!dlg.open) dlg.showModal();
      void loadTerms();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, bookId]);

  const handleAdd = async () => {
    if (!sourceTerm.trim()) return;
    try {
      await api.upsertGlossaryTerm({
        id: null,
        book_id: bookId,
        source_term: sourceTerm.trim(),
        target_term: doNotTranslate ? '' : targetTerm.trim(),
        is_do_not_translate: doNotTranslate,
        note: null,
      });
      setSourceTerm('');
      setTargetTerm('');
      setDoNotTranslate(false);
      await loadTerms();
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleExtract = async () => {
    setBusy(true);
    try {
      const next = await api.extractBookGlossary(bookId, providerId || undefined);
      setTerms(next);
      const pending = next.filter((t) => isAutoPending(t.note)).length;
      onNotify('info', `术语提取完成，新增待确认 ${pending} 条（确认后方才生效）`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const pendingCount = terms.filter((t) => isAutoPending(t.note)).length;

  return (
    <dialog
      data-help-topic="p08"
      ref={dlgRef}
      aria-labelledby={titleId}
      onClose={() => {
        if (dlgRef.current) dlgRef.current.returnValue = '';
        onClose();
      }}
      className="m-auto w-full max-w-2xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-6 text-[var(--ink)] shadow-xl"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 id={titleId} className="text-base font-bold text-[var(--ink)]">
          书籍术语表与禁翻表（10 秒快速确认）
        </h1>
        <div className="flex flex-wrap items-center gap-1.5">
          {pendingCount > 0 && (
            <>
              <Button
                size="sm"
                variant="outline"
                onClick={async () => {
                  try {
                    const n = await api.confirmBookGlossary(bookId);
                    await loadTerms();
                    onNotify('info', `已确认 ${n} 条术语，后续翻译生效`);
                  } catch (err) { onNotify('error', String(err)); }
                }}
              >
                <CheckCheck className="h-3.5 w-3.5" />
                全部确认（{pendingCount}）
              </Button>
              <Button
                size="sm"
                variant="ghost"
                onClick={async () => {
                  try {
                    const n = await api.discardBookGlossary(bookId);
                    await loadTerms();
                    onNotify('info', `已丢弃 ${n} 条未确认术语`);
                  } catch (err) { onNotify('error', String(err)); }
                }}
              >
                丢弃未确认
              </Button>
            </>
          )}
          <Button size="sm" variant="primary" disabled={busy} onClick={handleExtract}>
            <Sparkles className="h-3.5 w-3.5" />
            {busy ? '正在汇总提取...' : '整卷 OCR 自动提取'}
          </Button>
        </div>
      </div>

      <div className="mt-4 grid grid-cols-1 gap-2 sm:grid-cols-[1fr_1fr_auto_auto]">
        <Input
          value={sourceTerm}
          onChange={(e) => setSourceTerm(e.target.value)}
          placeholder="原文专有名词（如 太郎）"
        />
        <Input
          value={targetTerm}
          disabled={doNotTranslate}
          onChange={(e) => setTargetTerm(e.target.value)}
          placeholder={doNotTranslate ? '禁翻：保持原文' : '目标译名'}
        />
        <label className="flex items-center gap-1.5 px-2 text-xs text-[var(--ink-secondary)]">
          <input
            type="checkbox"
            checked={doNotTranslate}
            onChange={(e) => setDoNotTranslate(e.target.checked)}
          />
          禁翻
        </label>
        <Button size="sm" variant="secondary" onClick={handleAdd}>
          <Plus className="h-3.5 w-3.5" />
          添加
        </Button>
      </div>

      <div className="mt-4 max-h-72 space-y-1.5 overflow-y-auto rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3">
        {terms.length === 0 ? (
          <div className="py-6 text-center text-xs text-[var(--ink-muted)]">
            暂无术语约束。可手动添加，或跑完 OCR 后点击「整卷 OCR 自动提取」。
          </div>
        ) : (
          terms.map((t) => (
            <div
              key={t.id}
              className="flex items-center justify-between gap-2 rounded-md border border-[var(--border)] bg-[var(--surface)] px-3 py-2 text-xs"
            >
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-medium text-[var(--ink)]">{t.source_term}</span>
                <span>→</span>
                {t.is_do_not_translate ? (
                  <Badge tone="amber">禁翻</Badge>
                ) : (
                  <span className="text-[var(--accent)]">{t.target_term}</span>
                )}
                {isAutoPending(t.note) && <Badge tone="amber">待确认</Badge>}
                <Badge tone="neutral">{t.book_id ? '本书' : '全局'}</Badge>
              </div>
              <div className="flex items-center gap-1">
                {isAutoPending(t.note) && (
                  <Button
                    size="icon"
                    variant="ghost"
                    title="确认此条"
                    onClick={async () => {
                      try {
                        await api.upsertGlossaryTerm({ ...t, note: null });
                        await loadTerms();
                      } catch (err) { onNotify('error', String(err)); }
                    }}
                  >
                    <Check className="h-3.5 w-3.5 text-emerald-600" />
                  </Button>
                )}
                <Button
                size="icon"
                variant="ghost"
                onClick={async () => {
                  try {
                    await api.deleteGlossaryTerm(t.id);
                    await loadTerms();
                  } catch (err) {
                    onNotify('error', String(err));
                  }
                }}
              >
                <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
              </Button>
              </div>
            </div>
          ))
        )}
      </div>

      <form method="dialog" className="mt-4 flex justify-end">
        <Button type="submit" value="close" variant="outline" autoFocus>
          关闭
        </Button>
      </form>
    </dialog>
  );
}
