import {
  ArrowDown,
  ArrowUp,
  BookmarkPlus,
  BookText,
  ChevronLeft,
  ChevronRight,
  Download,
  Eraser,
  FileSpreadsheet,
  HelpCircle,
  Lock,
  MapPin,
  Merge,
  MousePointer2,
  Paintbrush,
  Play,
  PlusSquare,
  Redo2,
  RotateCcw,
  Square,
  Trash2,
  Undo2,
  Unlock,
} from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import type { PipelineProgressState } from '@/components/workbench/useWorkbenchState';
import type { PipelineMode, PromptTemplateItem, ProviderConfig, WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchToolbarProps {
  title: string;
  isQuickWorkspace?: boolean;
  progressText: string | null;
  pipelineProgress: PipelineProgressState | null;
  templates: PromptTemplateItem[];
  providers: ProviderConfig[];
  templateId: string;
  providerId: string;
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
  onPromoteQuick?: () => void;
  onResetQuick?: () => void;
}

const MODE_LABELS: { value: PipelineMode; label: string }[] = [
  { value: 'full', label: '模式：完整翻译' },
  { value: 'staggered', label: '模式：错峰一键翻（Basalt / 16GB 推荐）' },
  { value: 'detect', label: '模式：仅检测气泡' },
  { value: 'ocr_translate', label: '模式：按现有框 OCR+翻译' },
  { value: 'translate', label: '模式：仅重译' },
  { value: 'inpaint', label: '模式：仅消字' },
];

export function WorkbenchToolbar(props: WorkbenchToolbarProps) {
  const {
    title, isQuickWorkspace = false, progressText, pipelineProgress, templates, providers,
    templateId, providerId, pipelineMode, pageRangeText, pageRangeError,
    hasActivePage, pageIndex, pageCount, regionCount, pageLocked, running, toolMode,
    brushRadiusNorm, canUndo, canRedo, selectedCount, onToolModeChange, onBrushRadiusChange,
    onUndo, onRedo, onMergeSelected, onTogglePageLock, onPrevPage, onNextPage,
    onPrevRegion, onNextRegion, onOpenShortcuts, onTemplateChange, onProviderChange,
    onPipelineModeChange, onPageRangeChange, onRunBook, onRunPage, onRetryFailed,
    onCancel, onOpenGlossary, onOpenTextExchange, onOpenExport, onReleaseVram,
    onPromoteQuick, onResetQuick,
  } = props;

  const selectedProvider = providers.find((p) => p.provider_id === providerId);
  const isBasaltProvider = providerId === 'basalt-qwen4' || Boolean(selectedProvider?.name.toLowerCase().includes('basalt'));
  const showBasaltHint = !running && isBasaltProvider && pipelineMode === 'full';
  const stageBadge = pipelineProgress?.stage === 'visual'
    ? '阶段 1/2 视觉擦除'
    : pipelineProgress?.stage === 'translate'
      ? '阶段 2/2 大模型翻译'
      : null;

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <h1 className="truncate text-lg font-bold text-[var(--ink)]">工作台 · {title}</h1>
          <p className={cn('text-xs', pageRangeError ? 'text-[var(--danger)]' : 'text-[var(--ink-muted)]')}>
            {pageRangeError ?? progressText ?? '精修快捷键：Ctrl+Enter 保存跳下框 · PageUp/Down 翻页 · R 还原笔刷'}
          </p>
          {showBasaltHint && (
            <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-amber-700 dark:text-amber-300">
              <span>当前使用 Basalt 本地大模型，建议切换「错峰一键翻」避免与视觉模型抢占 16GB 显存</span>
              <button type="button" onClick={() => onPipelineModeChange('staggered')} className="rounded border border-amber-500/40 bg-amber-500/10 px-1.5 py-0.5 font-medium hover:bg-amber-500/20 cursor-pointer">
                切至错峰一键翻
              </button>
            </div>
          )}
          {running && pipelineProgress && pipelineProgress.total > 0 && (
            <div className="mt-1 flex max-w-lg items-center gap-2">
              {stageBadge && <span className="shrink-0 rounded bg-[var(--surface-muted)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--ink-secondary)]">{stageBadge}</span>}
              <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--surface-muted)]">
                <div className="h-full rounded-full bg-[var(--accent)] transition-all duration-200" style={{ width: `${pipelineProgress.percent}%` }} />
              </div>
              <span className="shrink-0 font-mono text-[11px] text-[var(--ink-secondary)]">
                {pipelineProgress.percent}% ({pipelineProgress.current}/{pipelineProgress.total})
              </span>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Select className="h-8 text-xs" value={templateId} onChange={(e) => onTemplateChange(e.target.value)}>
            {templates.map((t) => <option key={t.id} value={t.id}>模板：{t.name}</option>)}
          </Select>
          <Select className="h-8 text-xs" value={providerId} onChange={(e) => onProviderChange(e.target.value)}>
            {providers.map((p) => <option key={p.provider_id} value={p.provider_id}>{p.name}</option>)}
          </Select>
          <Select className="h-8 text-xs" disabled={running} value={pipelineMode} onChange={(e) => onPipelineModeChange(e.target.value as PipelineMode)} aria-label="流水线模式">
            {MODE_LABELS.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
          </Select>
          <Input
            className={cn('h-8 w-36 text-xs', pageRangeError && 'border-[var(--danger)] focus:border-[var(--danger)]')}
            disabled={running}
            value={pageRangeText}
            onChange={(e) => onPageRangeChange(e.target.value)}
            placeholder="页码如 1-5, 8（留空整卷）"
            title={pageRangeError ?? '留空按整卷增量；输入如 1-5, 8, 12-15 仅处理指定页'}
          />
          <Button size="sm" variant="primary" disabled={running || !!pageRangeError} onClick={onRunBook}>
            <Play className="h-3.5 w-3.5" />
            {pageRangeText.trim() ? '运行指定页' : '整卷运行'}
          </Button>
          {hasActivePage && (
            <Button size="sm" variant="secondary" disabled={running} onClick={onRunPage}>
              运行当前页
            </Button>
          )}
          <Button size="sm" variant="outline" disabled={running} onClick={onRetryFailed}>
            <RotateCcw className="h-3.5 w-3.5" />
            重跑失败页
          </Button>
          {running && (
            <Button size="sm" variant="danger" onClick={onCancel}>
              <Square className="h-3.5 w-3.5" />
              停止
            </Button>
          )}
          <Button size="sm" variant="outline" onClick={onOpenGlossary}>
            <BookText className="h-3.5 w-3.5" />
            术语表
          </Button>
          <Button size="sm" variant="outline" disabled={running} onClick={onOpenTextExchange}>
            <FileSpreadsheet className="h-3.5 w-3.5" />
            文本交换
          </Button>
          <Button size="sm" variant="outline" disabled={running} onClick={onOpenExport}>
            <Download className="h-3.5 w-3.5" />
            导出
          </Button>
          <Button size="sm" variant="ghost" onClick={onReleaseVram}>
            <Trash2 className="h-3.5 w-3.5" />
            释放显存
          </Button>
          {isQuickWorkspace && (
            <>
              <Button size="sm" variant="primary" disabled={running} onClick={onPromoteQuick}>
                <BookmarkPlus className="h-3.5 w-3.5" />
                转存到书架
              </Button>
              <Button size="sm" variant="outline" disabled={running} onClick={onResetQuick}>
                <Eraser className="h-3.5 w-3.5" />
                清空快速区
              </Button>
            </>
          )}
          <Button size="icon" variant="ghost" onClick={onOpenShortcuts} title="查看工作台与阅读器快捷键" aria-label="快捷键帮助">
            <HelpCircle className="h-4 w-4" />
          </Button>
        </div>
      </div>

      {hasActivePage && (
        <div className="flex flex-wrap items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 text-xs">
          <Button size="sm" variant={toolMode === 'select' ? 'primary' : 'ghost'} onClick={() => onToolModeChange('select')} title="快捷键 V">
            <MousePointer2 className="h-3.5 w-3.5" />
            选择编辑
          </Button>
          <Button size="sm" variant={toolMode === 'draw' ? 'primary' : 'ghost'} disabled={pageLocked || running} onClick={() => onToolModeChange('draw')} title="快捷键 D">
            <PlusSquare className="h-3.5 w-3.5" />
            划框新建
          </Button>
          <Button size="sm" variant={toolMode === 'restore_brush' ? 'primary' : 'ghost'} disabled={pageLocked || running} onClick={() => onToolModeChange('restore_brush')} title="还原笔刷 (R)：涂抹恢复原图局部">
            <Paintbrush className="h-3.5 w-3.5" />
            还原笔刷
          </Button>
          <Button size="sm" variant={toolMode === 'inpaint_brush' ? 'primary' : 'ghost'} disabled={pageLocked || running} onClick={() => onToolModeChange('inpaint_brush')} title="涂抹重擦 (E)：涂抹后局部调用 LaMa 消字">
            <Eraser className="h-3.5 w-3.5" />
            涂抹重擦
          </Button>
          {(toolMode === 'restore_brush' || toolMode === 'inpaint_brush') && (
            <label className="flex items-center gap-1.5 rounded bg-[var(--surface-muted)] px-2 py-0.5 text-[11px] text-[var(--ink-secondary)]" title="Alt + 滚轮也可调节笔刷半径">
              <span>半径</span>
              <input
                type="range"
                min={0.005}
                max={0.1}
                step={0.002}
                value={brushRadiusNorm}
                onChange={(e) => onBrushRadiusChange(Number(e.target.value))}
                className="h-1 w-20 cursor-pointer accent-[var(--accent)]"
              />
              <span className="w-8 text-right font-mono">{(brushRadiusNorm * 100).toFixed(1)}%</span>
            </label>
          )}
          <Button size="sm" variant={toolMode === 'issue' ? 'primary' : 'ghost'} onClick={() => onToolModeChange('issue')} title="快捷键 I">
            <MapPin className="h-3.5 w-3.5" />
            钉选问题
          </Button>
          <div className="mx-1 h-4 w-px bg-[var(--border)]" />
          <Button size="sm" variant="outline" disabled={pageLocked || running || !canUndo} onClick={onUndo} title="Ctrl+Z"><Undo2 className="h-3.5 w-3.5" />撤销</Button>
          <Button size="sm" variant="outline" disabled={pageLocked || running || !canRedo} onClick={onRedo} title="Ctrl+Y"><Redo2 className="h-3.5 w-3.5" />重做</Button>
          <Button size="sm" variant="outline" disabled={pageLocked || running || selectedCount < 2} onClick={onMergeSelected}><Merge className="h-3.5 w-3.5" />合并框 ({selectedCount})</Button>
          <Button size="sm" variant={pageLocked ? 'danger' : 'outline'} disabled={running} onClick={onTogglePageLock}>
            {pageLocked ? <Lock className="h-3.5 w-3.5" /> : <Unlock className="h-3.5 w-3.5" />}
            {pageLocked ? '整页已锁（解锁）' : '整页锁定'}
          </Button>
          <div className="mx-1 h-4 w-px bg-[var(--border)]" />
          <Button size="sm" variant="outline" disabled={pageIndex <= 0} onClick={onPrevPage} title="上一页 (PageUp / [)"><ChevronLeft className="h-3.5 w-3.5" />上一页</Button>
          <span className="px-1 font-mono text-[var(--ink-secondary)]">第 {pageIndex + 1} / {pageCount} 页</span>
          <Button size="sm" variant="outline" disabled={pageIndex >= pageCount - 1} onClick={onNextPage} title="下一页 (PageDown / ])">下一页<ChevronRight className="h-3.5 w-3.5" /></Button>
          <Button size="sm" variant="outline" disabled={regionCount === 0} onClick={onPrevRegion} title="上一个气泡 (Alt+↑ / Shift+Tab)"><ArrowUp className="h-3.5 w-3.5" />上一个气泡</Button>
          <Button size="sm" variant="outline" disabled={regionCount === 0} onClick={onNextRegion} title="下一个气泡 (Alt+↓ / Tab)"><ArrowDown className="h-3.5 w-3.5" />下一个气泡</Button>
        </div>
      )}
    </div>
  );
}
