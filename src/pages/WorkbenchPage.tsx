import { useCallback, useEffect, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { FolderSearch, Layers } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { RegionListPanel } from '@/components/workbench/RegionListPanel';
import { WorkbenchToolbar } from '@/components/workbench/WorkbenchToolbar';
import { api, nmPageCleanUrl, nmPageRawUrl } from '@/lib/tauri';
import type {
  BookSummary,
  PageItem,
  PipelineProgressEvent,
  PromptTemplateItem,
  ProviderConfig,
  RegionItem,
} from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchPageProps {
  books: BookSummary[];
  selectedBookId: string | null;
  onSelectBook: (bookId: string) => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function WorkbenchPage({
  books,
  selectedBookId,
  onSelectBook,
  onNotify,
}: WorkbenchPageProps) {
  const [pages, setPages] = useState<PageItem[]>([]);
  const [regions, setRegions] = useState<RegionItem[]>([]);
  const [templates, setTemplates] = useState<PromptTemplateItem[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [templateId, setTemplateId] = useState('');
  const [providerId, setProviderId] = useState('');
  const [activePageIdx, setActivePageIdx] = useState(0);
  const [viewMode, setViewMode] = useState<'raw' | 'clean'>('clean');
  const [running, setRunning] = useState(false);
  const [progressText, setProgressText] = useState<string | null>(null);
  const [busyRegionId, setBusyRegionId] = useState<string | null>(null);
  const [glossaryOpen, setGlossaryOpen] = useState(false);

  const loadBookPages = useCallback(async (bid: string) => {
    try {
      setPages(await api.listBookPages(bid));
    } catch (err) {
      onNotify('error', String(err));
    }
  }, [onNotify]);

  useEffect(() => {
    Promise.all([api.listPromptTemplates(), api.listProviders(), api.getSettingsMap()])
      .then(([ts, ps, settings]) => {
        setTemplates(ts);
        setProviders(ps);
        if (ts[0]) setTemplateId(ts[0].id);
        const activeId = String(settings['translation.active_provider_id'] ?? '');
        const matched = ps.find((p) => p.provider_id === activeId);
        if (matched) setProviderId(matched.provider_id);
        else if (ps[0]) setProviderId(ps[0].provider_id);
      })
      .catch((err) => onNotify('error', String(err)));
  }, [onNotify]);

  useEffect(() => {
    if (!selectedBookId) {
      setPages([]);
      return;
    }
    setActivePageIdx(0);
    void loadBookPages(selectedBookId);
  }, [selectedBookId, loadBookPages]);

  const activePage = pages[activePageIdx] ?? null;

  const loadRegions = useCallback(async (pid: string) => {
    try {
      setRegions(await api.listPageRegions(pid));
    } catch (err) {
      onNotify('error', String(err));
    }
  }, [onNotify]);

  useEffect(() => {
    if (!activePage) {
      setRegions([]);
      return;
    }
    void loadRegions(activePage.id);
  }, [activePage?.id, loadRegions]);

  useEffect(() => {
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      setProgressText(ev.payload.message);
      if (selectedBookId && ev.payload.book_id === selectedBookId) {
        void loadBookPages(selectedBookId);
      }
    });
    return () => {
      void unlistenPromise.then((u) => u());
    };
  }, [selectedBookId, loadBookPages]);

  const activeBook = books.find((b) => b.id === selectedBookId) ?? null;
  if (!activeBook) {
    return (
      <Card className="flex flex-col items-center justify-center p-14 text-center">
        <Layers className="h-10 w-10 text-[var(--ink-muted)]" />
        <p className="mt-3 text-sm font-medium text-[var(--ink)]">请先在书架选择一本书进入工作台</p>
        {books.length > 0 && (
          <Select className="mt-4 w-64" value="" onChange={(e) => e.target.value && onSelectBook(e.target.value)}>
            <option value="">快速选择书籍...</option>
            {books.map((b) => (
              <option key={b.id} value={b.id}>{b.title}</option>
            ))}
          </Select>
        )}
      </Card>
    );
  }

  const runPipeline = async (fn: () => Promise<{ succeeded: number; failed: number; skipped: number }>) => {
    setRunning(true);
    try {
      const res = await fn();
      await loadBookPages(activeBook.id);
      if (activePage) await loadRegions(activePage.id);
      onNotify('info', `流水线结束：成功 ${res.succeeded} 页，失败 ${res.failed} 页，跳过 ${res.skipped} 页`);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setRunning(false);
    }
  };

  const imageSrc = activePage
    ? viewMode === 'clean'
      ? nmPageCleanUrl(activePage.id, activePage.updated_at)
      : nmPageRawUrl(activePage.id)
    : '';

  return (
    <div className="flex h-full flex-col gap-3">
      <WorkbenchToolbar
        title={activeBook.title}
        progressText={progressText}
        templates={templates}
        providers={providers}
        templateId={templateId}
        providerId={providerId}
        hasActivePage={activePage !== null}
        running={running}
        onTemplateChange={setTemplateId}
        onProviderChange={setProviderId}
        onRunBook={() => void runPipeline(() => api.runBookPipeline(activeBook.id, templateId || undefined, providerId || undefined))}
        onRunPage={() => activePage && void runPipeline(() => api.runPagePipeline(activeBook.id, activePage.id, templateId || undefined, providerId || undefined))}
        onRetryFailed={() => void runPipeline(() => api.retryFailedPages(activeBook.id, templateId || undefined, providerId || undefined))}
        onCancel={() => void api.cancelPipeline()}
        onOpenGlossary={() => setGlossaryOpen(true)}
        onReleaseVram={async () => {
          try {
            await api.releaseVram();
            onNotify('info', '已释放视觉模型显存缓存');
          } catch (err) { onNotify('error', String(err)); }
        }}
      />

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 lg:grid-cols-[220px_1fr_320px]">
        <Card className="overflow-y-auto p-2">
          <div className="mb-2 px-2 text-xs font-semibold text-[var(--ink-muted)]">页面（{pages.length}）</div>
          <div className="space-y-1">
            {pages.map((p, idx) => (
              <button
                key={p.id}
                type="button"
                onClick={() => setActivePageIdx(idx)}
                className={cn(
                  'flex w-full items-center justify-between rounded-lg px-2 py-1.5 text-left text-xs cursor-pointer',
                  idx === activePageIdx ? 'bg-[var(--accent-soft)] text-[var(--accent)] font-medium' : 'hover:bg-[var(--surface-muted)]',
                )}
              >
                <span className="truncate">第 {p.page_index + 1} 页</span>
                <Badge tone={p.status === 'done' ? 'success' : p.status === 'failed' ? 'danger' : 'neutral'}>
                  {p.status}
                </Badge>
              </button>
            ))}
          </div>
        </Card>

        <Card className="flex flex-col overflow-hidden p-3">
          {activePage && (
            <>
              <div className="mb-2 flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex items-center gap-1.5">
                  <Button size="sm" variant={viewMode === 'clean' ? 'primary' : 'outline'} onClick={() => setViewMode('clean')}>
                    擦除底图
                  </Button>
                  <Button size="sm" variant={viewMode === 'raw' ? 'primary' : 'outline'} onClick={() => setViewMode('raw')}>
                    原图
                  </Button>
                  <Badge tone="accent">译:{activePage.translate_status}</Badge>
                  <Badge tone="success">擦:{activePage.inpaint_status}</Badge>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => {
                    try { await api.revealBookSource(activeBook.id, activePage.id); } catch (err) { onNotify('error', String(err)); }
                  }}
                >
                  <FolderSearch className="h-3.5 w-3.5" />
                  定位原图
                </Button>
              </div>
              {activePage.clean_file_missing && (
                <div className="mb-2 flex items-center justify-between rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-xs text-amber-800">
                  <span>擦除底图缓存缺失，已自动回退显示原图。</span>
                  <Button size="sm" variant="outline" disabled={running} onClick={() => void runPipeline(() => api.runPagePipeline(activeBook.id, activePage.id, templateId || undefined, providerId || undefined))}>
                    一键补跑本页
                  </Button>
                </div>
              )}
              {activePage.error_message && (
                <div className="mb-2 rounded-md border border-red-200 bg-[var(--danger-soft)] px-3 py-1.5 text-xs text-[var(--danger)]">
                  {activePage.error_message}
                </div>
              )}
              <div className="flex flex-1 items-center justify-center overflow-auto rounded-lg bg-slate-950/5 p-2">
                <div className="relative inline-block max-h-full max-w-full">
                  <img src={imageSrc} alt={`第 ${activePage.page_index + 1} 页`} className="max-h-[68vh] max-w-full object-contain" />
                  {regions.map((r, i) => (
                    <div
                      key={r.id}
                      style={{
                        left: `${r.bbox_x * 100}%`,
                        top: `${r.bbox_y * 100}%`,
                        width: `${r.bbox_w * 100}%`,
                        height: `${r.bbox_h * 100}%`,
                      }}
                      className="pointer-events-none absolute border border-blue-500/80 bg-blue-500/10"
                    >
                      <span className="bg-blue-600 px-1 text-[10px] font-bold text-white">#{i + 1}</span>
                    </div>
                  ))}
                </div>
              </div>
            </>
          )}
        </Card>

        <Card className="flex flex-col overflow-hidden">
          <div className="border-b border-[var(--border)] px-3 py-2 text-xs font-semibold text-[var(--ink)]">
            识别与翻译列表（{regions.length}）
          </div>
          <RegionListPanel
            regions={regions}
            busyRegionId={busyRegionId}
            onReInpaint={async (rid) => {
              setBusyRegionId(rid);
              try {
                await api.reInpaintRegion(rid);
                await loadBookPages(activeBook.id);
                onNotify('info', '已完成单框强制 LaMa 重擦');
              } catch (err) { onNotify('error', String(err)); }
              finally { setBusyRegionId(null); }
            }}
            onRetranslate={async (rid) => {
              setBusyRegionId(rid);
              try {
                await api.retranslateRegion(rid, templateId || undefined, providerId || undefined);
                if (activePage) await loadRegions(activePage.id);
                onNotify('info', '已完成单框重译');
              } catch (err) { onNotify('error', String(err)); }
              finally { setBusyRegionId(null); }
            }}
          />
        </Card>
      </div>

      <GlossaryModal
        open={glossaryOpen}
        bookId={activeBook.id}
        providerId={providerId || undefined}
        onClose={() => setGlossaryOpen(false)}
        onNotify={onNotify}
      />
    </div>
  );
}
