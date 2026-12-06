import {
  ArrowDown,
  ArrowUp,
  BookText,
  ChevronLeft,
  ChevronRight,
  Download,
  HelpCircle,
  Lock,
  MapPin,
  Merge,
  MousePointer2,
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
import { Select } from '@/components/ui/Input';
import type { PipelineProgressState } from '@/components/workbench/useWorkbenchState';
import type { PromptTemplateItem, ProviderConfig, WorkbenchToolMode } from '@/lib/types';

interface WorkbenchToolbarProps {
  title: string;
  progressText: string | null;
  pipelineProgress: PipelineProgressState | null;
  templates: PromptTemplateItem[];
  providers: ProviderConfig[];
  templateId: string;
  providerId: string;
  hasActivePage: boolean;
  pageIndex: number;
  pageCount: number;
  regionCount: number;
  pageLocked: boolean;
  running: boolean;
  toolMode: WorkbenchToolMode;
  canUndo: boolean;
  canRedo: boolean;
  selectedCount: number;
  onToolModeChange: (mode: WorkbenchToolMode) => void;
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
  onRunBook: () => void;
  onRunPage: () => void;
  onRetryFailed: () => void;
  onCancel: () => void;
  onOpenGlossary: () => void;
  onOpenExport: () => void;
  onReleaseVram: () => void;
}

export function WorkbenchToolbar(props: WorkbenchToolbarProps) {
  const {
    title, progressText, pipelineProgress, templates, providers, templateId, providerId,
    hasActivePage, pageIndex, pageCount, regionCount, pageLocked, running, toolMode,
    canUndo, canRedo, selectedCount, onToolModeChange, onUndo, onRedo, onMergeSelected,
    onTogglePageLock, onPrevPage, onNextPage, onPrevRegion, onNextRegion, onOpenShortcuts,
    onTemplateChange, onProviderChange, onRunBook, onRunPage, onRetryFailed,
    onCancel, onOpenGlossary, onOpenExport, onReleaseVram,
  } = props;

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <h1 className="truncate text-lg font-bold text-[var(--ink)]">工作台 · {title}</h1>
          <p className="text-xs text-[var(--ink-muted)]">
            {progressText ?? '精修快捷键：Ctrl+Enter 保存跳下框 · PageUp/Down 翻页 · 滚轮缩放 · 空格拖拽'}
          </p>
          {running && pipelineProgress && pipelineProgress.total > 0 && (
            <div className="mt-1 flex max-w-md items-center gap-2">
              <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--surface-muted)]">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-all duration-200"
                  style={{ width: `${pipelineProgress.percent}%` }}
                />
              </div>
              <span className="shrink-0 font-mono text-[11px] text-[var(--ink-secondary)]">
                {pipelineProgress.percent}% ({pipelineProgress.current}/{pipelineProgress.total})
              </span>
            </div>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Select className="h-8 text-xs" value={templateId} onChange={(e) => onTemplateChange(e.target.value)}>
            {templates.map((t) => (
              <option key={t.id} value={t.id}>模板：{t.name}</option>
            ))}
          </Select>
          <Select className="h-8 text-xs" value={providerId} onChange={(e) => onProviderChange(e.target.value)}>
            {providers.map((p) => (
              <option key={p.provider_id} value={p.provider_id}>{p.name}</option>
            ))}
          </Select>
          <Button size="sm" variant="primary" disabled={running} onClick={onRunBook}>
            <Play className="h-3.5 w-3.5" />
            整卷批翻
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
          <Button size="sm" variant="outline" disabled={running} onClick={onOpenExport}>
            <Download className="h-3.5 w-3.5" />
            导出
          </Button>
          <Button size="sm" variant="ghost" onClick={onReleaseVram}>
            <Trash2 className="h-3.5 w-3.5" />
            释放显存
          </Button>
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
          <Button size="sm" variant={toolMode === 'issue' ? 'primary' : 'ghost'} onClick={() => onToolModeChange('issue')} title="快捷键 I">
            <MapPin className="h-3.5 w-3.5" />
            钉选问题
          </Button>
          <div className="mx-1 h-4 w-px bg-[var(--border)]" />
          <Button size="sm" variant="outline" disabled={pageLocked || running || !canUndo} onClick={onUndo} title="Ctrl+Z">
            <Undo2 className="h-3.5 w-3.5" />
            撤销
          </Button>
          <Button size="sm" variant="outline" disabled={pageLocked || running || !canRedo} onClick={onRedo} title="Ctrl+Y">
            <Redo2 className="h-3.5 w-3.5" />
            重做
          </Button>
          <Button size="sm" variant="outline" disabled={pageLocked || running || selectedCount < 2} onClick={onMergeSelected}>
            <Merge className="h-3.5 w-3.5" />
            合并框 ({selectedCount})
          </Button>
          <Button size="sm" variant={pageLocked ? 'danger' : 'outline'} disabled={running} onClick={onTogglePageLock}>
            {pageLocked ? <Lock className="h-3.5 w-3.5" /> : <Unlock className="h-3.5 w-3.5" />}
            {pageLocked ? '整页已锁（解锁）' : '整页锁定'}
          </Button>
          <div className="mx-1 h-4 w-px bg-[var(--border)]" />
          <Button size="sm" variant="outline" disabled={pageIndex <= 0} onClick={onPrevPage} title="上一页 (PageUp / [)">
            <ChevronLeft className="h-3.5 w-3.5" />
            上一页
          </Button>
          <span className="px-1 font-mono text-[var(--ink-secondary)]">
            第 {pageIndex + 1} / {pageCount} 页
          </span>
          <Button size="sm" variant="outline" disabled={pageIndex >= pageCount - 1} onClick={onNextPage} title="下一页 (PageDown / ])">
            下一页
            <ChevronRight className="h-3.5 w-3.5" />
          </Button>
          <Button size="sm" variant="outline" disabled={regionCount === 0} onClick={onPrevRegion} title="上一个气泡 (Alt+↑ / Shift+Tab)">
            <ArrowUp className="h-3.5 w-3.5" />
            上一个气泡
          </Button>
          <Button size="sm" variant="outline" disabled={regionCount === 0} onClick={onNextRegion} title="下一个气泡 (Alt+↓ / Tab)">
            <ArrowDown className="h-3.5 w-3.5" />
            下一个气泡
          </Button>
        </div>
      )}
    </div>
  );
}
