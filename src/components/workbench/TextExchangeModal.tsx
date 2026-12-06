import { useEffect, useId, useRef, useState } from 'react';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { FileDown, FileUp, X } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { api } from '@/lib/tauri';
import {
  exportBookToJson,
  exportBookToLabelPlus,
  parseTextExchange,
  planTextImport,
  type TextImportPlan,
} from '@/lib/textExchange';
import type { BookSummary, IssueMarkerItem, PageItem, RegionItem } from '@/lib/types';
import type { Snapshot } from '@/components/workbench/usePageHistory';

interface TextExchangeModalProps {
  open: boolean;
  book: BookSummary;
  pages: PageItem[];
  issues: IssueMarkerItem[];
  onPushHistory: (pageId: string, snap: Snapshot) => void;
  onAfterImport: () => Promise<void>;
  onClose: () => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function TextExchangeModal({
  open,
  book,
  pages,
  issues,
  onPushHistory,
  onAfterImport,
  onClose,
  onNotify,
}: TextExchangeModalProps) {
  const dlgRef = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [busy, setBusy] = useState(false);
  const [plan, setPlan] = useState<{
    filename: string;
    format: 'json' | 'labelplus';
    plan: TextImportPlan;
    regionsByPage: Map<string, RegionItem[]>;
  } | null>(null);

  useEffect(() => {
    const dlg = dlgRef.current;
    if (!dlg) return;
    if (open && !dlg.open) {
      setPlan(null);
      dlg.showModal();
    } else if (!open && dlg.open) {
      dlg.close();
    }
  }, [open]);

  const loadAllRegions = async () => {
    const map = new Map<string, RegionItem[]>();
    const lists = await Promise.all(pages.map((p) => api.listPageRegions(p.id)));
    pages.forEach((p, idx) => map.set(p.id, lists[idx] ?? []));
    return map;
  };

  const handleExport = async (kind: 'json' | 'labelplus') => {
    if (busy || pages.length === 0) return;
    const ext = kind === 'json' ? 'json' : 'txt';
    const picked = await saveDialog({
      title: kind === 'json' ? '导出整书校对 JSON' : '导出整书 LabelPlus TXT',
      defaultPath: `${book.title}_校对文本.${ext}`,
      filters: [{ name: kind === 'json' ? '校对 JSON' : 'LabelPlus TXT', extensions: [ext] }],
    }).catch(() => null);
    if (!picked) return;

    setBusy(true);
    try {
      const regionsByPage = await loadAllRegions();
      const content = kind === 'json'
        ? exportBookToJson(book.title, pages, regionsByPage)
        : exportBookToLabelPlus(book.title, pages, regionsByPage);
      await api.writeExportedTextFile(picked, content);
      onNotify('info', `已导出校对文本：${picked}`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePickImport = async () => {
    if (busy || pages.length === 0) return;
    const picked = await openDialog({
      title: '选择校对文本（NewManga JSON / LabelPlus TXT）',
      multiple: false,
      filters: [{ name: '校对文本', extensions: ['json', 'txt'] }],
    }).catch(() => null);
    const path = typeof picked === 'string' ? picked : null;
    if (!path) return;

    setBusy(true);
    try {
      const [content, regionsByPage] = await Promise.all([api.readImportTextFile(path), loadAllRegions()]);
      const parsed = parseTextExchange(content, path);
      const nextPlan = planTextImport(pages, regionsByPage, parsed.pages);
      const fname = path.replaceAll('\\', '/').split('/').pop() ?? path;
      setPlan({ filename: fname, format: parsed.format, plan: nextPlan, regionsByPage });
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleConfirmImport = async () => {
    if (!plan || busy || plan.plan.willUpdateCount === 0) return;
    setBusy(true);
    try {
      let appliedPages = 0;
      for (const [pageId, updates] of plan.plan.pageUpdates.entries()) {
        const page = pages.find((p) => p.id === pageId);
        const orig = plan.regionsByPage.get(pageId);
        if (!page || !orig) continue;
        const links = issues.filter((m) => m.page_id === pageId).map(({ id, region_id }) => ({ id, region_id }));
        const nextRegions = orig.map((r) => {
          const nextTxt = updates.get(r.id);
          return nextTxt === undefined ? r : { ...r, translated_text: nextTxt, manual_edited: true };
        });
        await api.syncPageRegionsSnapshot(pageId, page.updated_at, nextRegions, orig, links, links);
        onPushHistory(pageId, { regions: orig, links });
        appliedPages += 1;
      }
      await onAfterImport();
      onNotify('info', `校对文本回填完成：更新 ${plan.plan.willUpdateCount} 条译文（涉及 ${appliedPages} 页，支持 Ctrl+Z 撤销）`);
      onClose();
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog
      ref={dlgRef}
      aria-labelledby={titleId}
      onCancel={(e) => { if (busy) e.preventDefault(); }}
      onClose={onClose}
      onClick={(e) => { if (!busy && e.target === dlgRef.current) onClose(); }}
      className="m-auto w-full max-w-lg rounded-xl border border-[var(--border)] bg-[var(--surface)] p-5 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] pb-3">
        <div>
          <h2 id={titleId} className="text-sm font-semibold">校对文本导入导出（JSON / LabelPlus）</h2>
          <p className="text-xs text-[var(--ink-muted)]">仅匹配已有气泡并跳过译文锁与整页锁定页面，支持逐页撤销。</p>
        </div>
        <Button size="icon" variant="ghost" disabled={busy} onClick={onClose} aria-label="关闭">
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="mt-4 space-y-4 text-xs">
        <div className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3">
          <div className="mb-2 font-medium text-[var(--ink-secondary)]">导出整书校对文本</div>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" disabled={busy || pages.length === 0} onClick={() => void handleExport('json')}>
              <FileDown className="h-3.5 w-3.5" />
              导出 NewManga JSON
            </Button>
            <Button size="sm" variant="outline" disabled={busy || pages.length === 0} onClick={() => void handleExport('labelplus')}>
              <FileDown className="h-3.5 w-3.5" />
              导出 LabelPlus TXT
            </Button>
          </div>
        </div>

        <div className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3 space-y-2.5">
          <div className="flex items-center justify-between">
            <span className="font-medium text-[var(--ink-secondary)]">导入并预览回填</span>
            <Button size="sm" variant="secondary" disabled={busy || pages.length === 0} onClick={() => void handlePickImport()}>
              <FileUp className="h-3.5 w-3.5" />
              选择文件预览...
            </Button>
          </div>

          {plan && (
            <div className="space-y-2 rounded-md border border-[var(--border)] bg-[var(--surface)] p-3">
              <div className="font-medium text-[var(--ink)]">
                {plan.filename}（识别格式：{plan.format === 'json' ? 'JSON' : 'LabelPlus TXT'}）
              </div>
              <div className="grid grid-cols-2 gap-1.5 font-mono text-[11px]">
                <span className="text-emerald-600">将更新：{plan.plan.willUpdateCount} 条</span>
                <span className="text-amber-600">锁跳过：{plan.plan.lockedSkippedCount} 条</span>
                <span className="text-rose-600">未匹配：{plan.plan.unmatchedCount} 条</span>
                <span className="text-[var(--ink-muted)]">无变化：{plan.plan.unchangedCount} 条</span>
              </div>
              {plan.plan.unmatchedSamples.length > 0 && (
                <div className="rounded bg-[var(--danger-soft)] p-2 text-[11px] text-[var(--danger)]">
                  {plan.plan.unmatchedSamples.map((s, idx) => <div key={idx}>{s}</div>)}
                </div>
              )}
              <div className="flex justify-end gap-2 pt-1">
                <Button size="sm" variant="ghost" disabled={busy} onClick={() => setPlan(null)}>清除预览</Button>
                <Button
                  size="sm"
                  variant="primary"
                  disabled={busy || plan.plan.willUpdateCount === 0}
                  onClick={() => void handleConfirmImport()}
                >
                  确认回填 {plan.plan.willUpdateCount} 条译文
                </Button>
              </div>
            </div>
          )}
        </div>
      </div>
    </dialog>
  );
}
