import { TranslationModeSelect, summary } from './TranslationModeSelect';
import { unavailable, type TranslationMode } from '@/lib/translation';
import {
  BookmarkPlus,
  BookText,
  Download,
  Eraser,
  FileSpreadsheet,
  HelpCircle,
  Play,
  RotateCcw,
  Square,
  Trash2,
} from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { BasaltPlanSwitcher } from '@/components/workbench/BasaltPlanSwitcher';
import { PipelineProgressPanel } from '@/components/workbench/PipelineProgressPanel';
import type { PipelineProgressBoard } from '@/components/workbench/usePipelineProgress';
import { WorkbenchEditBar } from '@/components/workbench/WorkbenchEditBar';
import { isBasaltProvider } from '@/lib/workbenchPrefs';
import type { LanguageHint, PageItem, PipelineMode, PromptTemplateItem, ProviderConfig, VramResidencyStatus, WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchToolbarProps {
  title: string;
  isQuickWorkspace?: boolean;
  bookLanguageHint?: LanguageHint;
  progressText: string | null;
  progressBoard: PipelineProgressBoard | null;
  pages: PageItem[];
  vramStatus: VramResidencyStatus | null;
  templates: PromptTemplateItem[];
  providers: ProviderConfig[];
  templateId: string;
  providerId: string;
  assistance: React.ReactNode;
  savingMode: boolean;
  onModeChange: (mode: TranslationMode) => void;
  pipelineMode: PipelineMode;
  pageRangeText: string;
  pageRangeError: string | null;
  hasActivePage: boolean;
  pageIndex: number;
  pageCount: number;
  regionCount: number;
  pageLocked: boolean;
  running: boolean;
  toolMode: WorkbenchToolMode;
  brushRadiusNorm: number;
  canUndo: boolean;
  canRedo: boolean;
  selectedCount: number;
  /** 多选里含加锁框：透传给编辑栏的合并按钮做禁用 */
  selectionHasLock?: boolean;
  onToolModeChange: (mode: WorkbenchToolMode) => void;
  onBrushRadiusChange: (radius: number) => void;
  onUndo: () => void;
  onRedo: () => void;
  onMergeSelected: () => void;
  onTogglePageLock: () => void;
  onPrevPage: () => void;
  onNextPage: () => void;
  onPrevRegion: () => void;
  onNextRegion: () => void;
  onOpenShortcuts: () => void;
  onTemplateChange: (id: string) => void;
  onProviderChange: (id: string) => void;
  onApplyBasaltPlan?: (id: string, templateId?: string) => void;
  onPipelineModeChange: (mode: PipelineMode) => void;
  onPageRangeChange: (text: string) => void;
  onRunBook: () => void;
  onRunPage: () => void;
  onRetryFailed: () => void;
  onCancel: () => void;
  onOpenGlossary: () => void;
  onOpenTextExchange: () => void;
  onOpenExport: () => void;
  onReleaseVram: () => void;
  onDismissProgress: () => void;
  onJumpToPageId: (pageId: string) => void;
  onPromoteQuick?: () => void;
  onResetQuick?: () => void;
  leftCollapsed: boolean;
  rightCollapsed: boolean;
  onToggleLeft: () => void;
  onToggleRight: () => void;
}

const MODE_LABELS: { value: PipelineMode; label: string }[] = [
  { value: 'staggered', label: '错峰一键翻 (推荐)' },
  { value: 'full', label: '完整翻译' },
  { value: 'detect', label: '仅检测气泡' },
  { value: 'ocr_translate', label: 'OCR + 翻译' },
  { value: 'translate', label: '仅重译' },
  { value: 'inpaint', label: '仅消字' },
  { value: 'retypeset', label: '重新排版渲染' },
];

export function WorkbenchToolbar(props: WorkbenchToolbarProps) {
  const {
    title, isQuickWorkspace = false, bookLanguageHint, progressText, progressBoard, pages, vramStatus, templates, providers,
    templateId, providerId, assistance, savingMode, onModeChange, pipelineMode, pageRangeText, pageRangeError,
    hasActivePage, pageIndex, pageCount, regionCount, pageLocked, running, toolMode,
    brushRadiusNorm, canUndo, canRedo, selectedCount, selectionHasLock, onToolModeChange, onBrushRadiusChange,
    onUndo, onRedo, onMergeSelected, onTogglePageLock, onPrevPage, onNextPage,
    onPrevRegion, onNextRegion, onOpenShortcuts, onTemplateChange, onProviderChange, onApplyBasaltPlan,
    onPipelineModeChange, onPageRangeChange, onRunBook, onRunPage, onRetryFailed,
    onCancel, onOpenGlossary, onOpenTextExchange, onOpenExport, onReleaseVram,
    onDismissProgress, onJumpToPageId,
    onPromoteQuick, onResetQuick, leftCollapsed, rightCollapsed, onToggleLeft, onToggleRight,
  } = props;

  const provider = providers.find(p => p.provider_id === providerId);
  const noTranslation = ['inpaint', 'detect', 'retypeset'].includes(pipelineMode);
  const blocked = !noTranslation && (!provider || !!unavailable(provider));
  const showBasaltHint = !running && isBasaltProvider(providerId, providers) && pipelineMode === 'full';
  const resident = Boolean(vramStatus && (vramStatus.visual_loaded || vramStatus.local_llm_origins.length > 0));
  const vramTooltip = resident && vramStatus
    ? `模型驻留中（${[vramStatus.active_visual_slot ? `视觉:${vramStatus.active_visual_slot}` : '', vramStatus.local_llm_origins.length > 0 ? '本地LLM' : ''].filter(Boolean).join(' + ')}）${vramStatus.remaining_secs != null ? `，约 ${Math.ceil(vramStatus.remaining_secs / 60)} 分钟后自动卸载` : ''}；点击立即释放`
    : '释放视觉显存并卸载本机大模型';

  const statusText = pageRangeError ?? progressText ?? (noTranslation ? '当前运行模式不涉及翻译' : provider ? summary(provider) : '请选择翻译模型');
  const formatProviderOption = (p: ProviderConfig) => {
    if (!p.model || isBasaltProvider(p.provider_id, providers) || p.name.toLowerCase().includes(p.model.toLowerCase())) {
      return p.name;
    }
    const shortModel = p.model.replace(/^models\//, '');
    return `${p.name} · ${shortModel}`;
  };

  return (
    <div className="space-y-1.5">
      {/* 第 1 层：上下双行自适应控制栏（第 1 行：书名+方案切换+低频工具；第 2 行：模型/模式/运行+状态摘要） */}
      <div className="space-y-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5">
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
            <h1 className="max-w-[260px] truncate text-sm font-bold text-[var(--ink)] xl:max-w-[420px]" title={title}>
              工作台 · {title}
            </h1>
            {showBasaltHint && (
              <button
                type="button"
                onClick={() => onPipelineModeChange('staggered')}
                className="shrink-0 whitespace-nowrap rounded border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 text-[11px] font-medium text-amber-700 hover:bg-amber-500/20 cursor-pointer"
                title="Basalt 本地大模型建议错峰运行以防 16GB 显存溢出"
              >
                切回错峰一键翻
              </button>
            )}
            <BasaltPlanSwitcher
              providers={providers}
              providerId={providerId}
              templateId={templateId}
              languageHint={bookLanguageHint}
              disabled={running || savingMode}
              onChange={onApplyBasaltPlan ?? onProviderChange}
            />
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-1">
            <Button size="sm" variant="outline" className="h-7 px-2 text-xs" onClick={onOpenGlossary}>
              <BookText className="h-3 w-3" />
              术语表
            </Button>
            <Button size="sm" variant="outline" className="h-7 px-2 text-xs" disabled={running} onClick={onOpenTextExchange}>
              <FileSpreadsheet className="h-3 w-3" />
              文本
            </Button>
            <Button size="sm" variant="outline" className="h-7 px-2 text-xs" disabled={running} onClick={onOpenExport}>
              <Download className="h-3 w-3" />
              导出
            </Button>
            <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" onClick={onReleaseVram} title={vramTooltip}>
              {resident && <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />}
              <Trash2 className="h-3 w-3" />
              释显存
            </Button>
            {isQuickWorkspace && (
              <>
                <Button size="sm" variant="primary" className="h-7 px-2 text-xs" disabled={running} onClick={onPromoteQuick}>
                  <BookmarkPlus className="h-3 w-3" />
                  转存
                </Button>
                <Button size="sm" variant="outline" className="h-7 px-2 text-xs" disabled={running} onClick={onResetQuick}>
                  <Eraser className="h-3 w-3" />
                  清空
                </Button>
              </>
            )}
            <Button size="icon" variant="ghost" className="h-7 w-7" onClick={onOpenShortcuts} title="查看快捷键" aria-label="快捷键帮助">
              <HelpCircle className="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-[var(--border)]/70 pt-1.5">
          <div className="flex flex-wrap items-center gap-1">
            <Select className="h-7 w-48 max-w-full text-xs" disabled={running || savingMode} value={providerId} onChange={(e) => onProviderChange(e.target.value)} aria-label="翻译模型" title={provider ? `${provider.name} (${provider.model})` : undefined}>
              {providers.map((p) => <option key={p.provider_id} value={p.provider_id} title={p.model}>{formatProviderOption(p)}</option>)}
            </Select>
            <Select className="h-7 w-40 max-w-full text-xs" disabled={running || savingMode} value={templateId} onChange={(e) => onTemplateChange(e.target.value)} aria-label="翻译模板">
              {templates.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}{t.id === 'builtin-ja-casual' || t.id === 'builtin-ko-webtoon' ? '（推荐）' : ''}
                </option>
              ))}
            </Select>
            {provider && <TranslationModeSelect provider={provider} disabled={running || savingMode || noTranslation} onChange={onModeChange} />}
            <Select className="h-7 w-36 max-w-full text-xs" disabled={running} value={pipelineMode} onChange={(e) => onPipelineModeChange(e.target.value as PipelineMode)} aria-label="运行模式">
              {MODE_LABELS.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
            </Select>
            <Input
              className={cn('h-7 w-20 text-xs', pageRangeError && 'border-[var(--danger)] focus:border-[var(--danger)]')}
              disabled={running}
              value={pageRangeText}
              onChange={(e) => onPageRangeChange(e.target.value)}
              placeholder="页码 1-5"
              title={pageRangeError ?? '留空整卷增量；如 1-5, 8 仅跑指定页'}
            />
            <Button size="sm" variant="primary" className="h-7 px-2.5 text-xs" disabled={running || savingMode || blocked || !!pageRangeError} onClick={onRunBook}>
              <Play className="h-3 w-3" />
              {pageRangeText.trim() ? '运行指定页' : '整卷运行'}
            </Button>
            {hasActivePage && (
              <Button size="sm" variant="secondary" className="h-7 px-2 text-xs" disabled={running || savingMode || blocked} onClick={onRunPage}>
                当前页
              </Button>
            )}
            <Button size="sm" variant="outline" className="h-7 px-2 text-xs" disabled={running || savingMode} onClick={onRetryFailed} title="重试失败页，保留已完成的分支。已擦除待翻译的队列请用错峰整卷运行继续。">
              <RotateCcw className="h-3 w-3" />
              重跑失败
            </Button>
            {assistance}
            {running && (
              <Button size="sm" variant="danger" className="h-7 px-2 text-xs" onClick={onCancel}>
                <Square className="h-3 w-3" />
                停止
              </Button>
            )}
          </div>

          {(pageRangeError || !progressBoard) && (
            <p
              className={cn('min-w-[180px] flex-1 truncate text-right text-[11px]', pageRangeError ? 'text-[var(--danger)]' : 'text-[var(--ink-secondary)]')}
              role="status"
              title={`${statusText} · Ctrl+Enter 保存跳下框 · PageUp/Down 翻页`}
            >
              {statusText}
            </p>
          )}
        </div>
      </div>

      {/* 第 1.5 层：可折叠多阶段进度条面板 */}
      {progressBoard && (
        <PipelineProgressPanel
          board={progressBoard}
          pages={pages}
          onJumpToPageId={onJumpToPageId}
          onDismiss={onDismissProgress}
        />
      )}

      {/* 第 2 层：紧凑精修编辑与翻页栏 */}
      {hasActivePage && (
        <WorkbenchEditBar
          pageIndex={pageIndex}
          pageCount={pageCount}
          regionCount={regionCount}
          pageLocked={pageLocked}
          running={running}
          toolMode={toolMode}
          brushRadiusNorm={brushRadiusNorm}
          canUndo={canUndo}
          canRedo={canRedo}
          selectedCount={selectedCount}
          selectionHasLock={selectionHasLock}
          onToolModeChange={onToolModeChange}
          onBrushRadiusChange={onBrushRadiusChange}
          onUndo={onUndo}
          onRedo={onRedo}
          onMergeSelected={onMergeSelected}
          onTogglePageLock={onTogglePageLock}
          onPrevPage={onPrevPage}
          onNextPage={onNextPage}
          onPrevRegion={onPrevRegion}
          onNextRegion={onNextRegion}
          leftCollapsed={leftCollapsed}
          rightCollapsed={rightCollapsed}
          onToggleLeft={onToggleLeft}
          onToggleRight={onToggleRight}
        />
      )}
    </div>
  );
}
