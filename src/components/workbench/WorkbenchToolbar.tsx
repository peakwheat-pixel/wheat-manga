import {
  BookText,
  Download,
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
import type { PromptTemplateItem, ProviderConfig, WorkbenchToolMode } from '@/lib/types';

interface WorkbenchToolbarProps {
  title: string;
  progressText: string | null;
  templates: PromptTemplateItem[];
  providers: ProviderConfig[];
  templateId: string;
  providerId: string;
  hasActivePage: boolean;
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
    title, progressText, templates, providers, templateId, providerId,
    hasActivePage, pageLocked, running, toolMode, canUndo, canRedo, selectedCount,
    onToolModeChange, onUndo, onRedo, onMergeSelected, onTogglePageLock,
    onTemplateChange, onProviderChange, onRunBook, onRunPage, onRetryFailed,
    onCancel, onOpenGlossary, onOpenExport, onReleaseVram,
  } = props;

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h1 className="text-lg font-bold text-[var(--ink)]">工作台 · {title}</h1>
          <p className="text-xs text-[var(--ink-muted)]">
            {progressText ?? '精修快捷键：Ctrl+Z 撤销 · Ctrl+Y 重做 · 滚轮缩放 · 空格拖拽平移'}
          </p>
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
        </div>
      </div>

      {hasActivePage && (
        <div className="flex flex-wrap items-center gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2.5 py-1.5 text-xs">
          <Button size="sm" variant={toolMode === 'select' ? 'primary' : 'ghost'} onClick={() => onToolModeChange('select')}>
            <MousePointer2 className="h-3.5 w-3.5" />
            选择编辑
          </Button>
          <Button size="sm" variant={toolMode === 'draw' ? 'primary' : 'ghost'} disabled={pageLocked || running} onClick={() => onToolModeChange('draw')}>
            <PlusSquare className="h-3.5 w-3.5" />
            划框新建
          </Button>
          <Button size="sm" variant={toolMode === 'issue' ? 'primary' : 'ghost'} onClick={() => onToolModeChange('issue')}>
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
        </div>
      )}
    </div>
  );
}
