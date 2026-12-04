import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { Layers } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { RegionListPanel } from '@/components/workbench/RegionListPanel';
import { WorkbenchCanvas } from '@/components/workbench/WorkbenchCanvas';
import { WorkbenchToolbar } from '@/components/workbench/WorkbenchToolbar';
import { api } from '@/lib/tauri';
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
  const lastReloadAtRef = useRef<number>(0);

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
        const now = Date.now();
        const isTerminal = ev.payload.stage === 'finished' || ev.payload.stage === 'canceled';
        if (isTerminal || now - lastReloadAtRef.current >= 300) {
          lastReloadAtRef.current = now;
          void loadBookPages(selectedBookId);
        }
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

        <WorkbenchCanvas
          activePage={activePage}
          regions={regions}
          viewMode={viewMode}
          running={running}
          onViewModeChange={setViewMode}
          onRevealSource={async (pid) => {
            try { await api.revealBookSource(activeBook.id, pid); } catch (err) { onNotify('error', String(err)); }
          }}
          onReInpaintMissingPage={(pid) => {
            void runPipeline(() => api.runPagePipeline(activeBook.id, pid, templateId || undefined, providerId || undefined, 'inpaint'));
          }}
        />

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
