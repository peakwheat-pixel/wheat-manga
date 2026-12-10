import {
  ArrowDown,
  ArrowUp,
  ChevronLeft,
  ChevronRight,
  Eraser,
  Lock,
  MapPin,
  Merge,
  MousePointer2,
  Paintbrush,
  PanelLeft,
  PanelRight,
  PlusSquare,
  Redo2,
  Undo2,
  Unlock,
} from 'lucide-react';
import { Button } from '@/components/ui/Button';
import type { WorkbenchToolMode } from '@/lib/types';
import { cn } from '@/lib/utils';

interface WorkbenchEditBarProps {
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
  /** 多选里含加锁框：合并按钮禁用。本组件拿不到气泡列表，由父组件判断后传入 */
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
  leftCollapsed: boolean;
  rightCollapsed: boolean;
  onToggleLeft: () => void;
  onToggleRight: () => void;
}

export function WorkbenchEditBar(props: WorkbenchEditBarProps) {
  const {
    pageIndex, pageCount, regionCount, pageLocked, running, toolMode, brushRadiusNorm,
    canUndo, canRedo, selectedCount, selectionHasLock = false, onToolModeChange, onBrushRadiusChange, onUndo, onRedo,
    onMergeSelected, onTogglePageLock, onPrevPage, onNextPage, onPrevRegion, onNextRegion,
    leftCollapsed, rightCollapsed, onToggleLeft, onToggleRight,
  } = props;

  return (
    <div className="flex flex-wrap items-center justify-between gap-1.5 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-2 py-1 text-xs">
      <div className="flex flex-wrap items-center gap-1">
        <Button
          size="icon"
          variant={leftCollapsed ? 'ghost' : 'secondary'}
          className="h-7 w-7"
          onClick={onToggleLeft}
          title={leftCollapsed ? '展开左侧页面栏' : '折叠左侧页面栏'}
          aria-label="切换左侧页面栏"
        >
          <PanelLeft className="h-3.5 w-3.5" />
        </Button>
        <div className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
          {([
            ['select', '选择', MousePointer2, '选择编辑 (V)', false],
            ['draw', '划框', PlusSquare, '划框新建 (D)', pageLocked || running],
            ['restore_brush', '还原', Paintbrush, '还原笔刷 (R)：涂抹恢复原图局部', pageLocked || running],
            ['inpaint_brush', '重擦', Eraser, '涂抹重擦 (E)：涂抹后局部 LaMa 消字', pageLocked || running],
            ['issue', '打点', MapPin, '钉选问题 (I)', false],
          ] as const).map(([mode, label, Icon, tip, dis]) => (
            <button
              key={mode}
              type="button"
              disabled={dis}
              onClick={() => onToolModeChange(mode)}
              title={tip}
              className={cn(
                'inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] whitespace-nowrap cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed',
                toolMode === mode ? 'bg-[var(--accent)] text-white font-medium' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
              )}
            >
              <Icon className="h-3.5 w-3.5 shrink-0" />
              {label}
            </button>
          ))}
        </div>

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
              className="h-1 w-16 cursor-pointer accent-[var(--accent)]"
            />
            <span className="w-8 text-right font-mono">{(brushRadiusNorm * 100).toFixed(1)}%</span>
          </label>
        )}

        <div className="mx-0.5 h-4 w-px bg-[var(--border)]" />

        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={pageLocked || running || !canUndo} onClick={onUndo} title="撤销 (Ctrl+Z)">
          <Undo2 className="h-3.5 w-3.5" />
          撤销
        </Button>
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={pageLocked || running || !canRedo} onClick={onRedo} title="重做 (Ctrl+Y)">
          <Redo2 className="h-3.5 w-3.5" />
          重做
        </Button>
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={pageLocked || running || selectedCount < 2 || selectionHasLock} onClick={onMergeSelected} title="合并多选的气泡框">
          <Merge className="h-3.5 w-3.5" />
          合并({selectedCount})
        </Button>
        <Button size="sm" variant={pageLocked ? 'danger' : 'outline'} className="h-7 px-2 text-[11px]" disabled={running} onClick={onTogglePageLock}>
          {pageLocked ? <Lock className="h-3.5 w-3.5" /> : <Unlock className="h-3.5 w-3.5" />}
          {pageLocked ? '整页已锁' : '锁整页'}
        </Button>
      </div>

      <div className="flex items-center gap-1">
        <Button size="sm" variant="outline" className="h-7 px-1.5 text-[11px]" disabled={pageIndex <= 0} onClick={onPrevPage} title="上一页 (PageUp / [)">
          <ChevronLeft className="h-3.5 w-3.5" />
        </Button>
        <span className="px-1 font-mono text-[11px] whitespace-nowrap text-[var(--ink-secondary)]">
          {pageIndex + 1} / {pageCount} 页
        </span>
        <Button size="sm" variant="outline" className="h-7 px-1.5 text-[11px]" disabled={pageIndex >= pageCount - 1} onClick={onNextPage} title="下一页 (PageDown / ])">
          <ChevronRight className="h-3.5 w-3.5" />
        </Button>
        <div className="mx-0.5 h-4 w-px bg-[var(--border)]" />
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={regionCount === 0} onClick={onPrevRegion} title="上一个气泡 (Alt+↑ / Shift+Tab)">
          <ArrowUp className="h-3.5 w-3.5" />
          上框
        </Button>
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={regionCount === 0} onClick={onNextRegion} title="下一个气泡 (Alt+↓ / Tab)">
          <ArrowDown className="h-3.5 w-3.5" />
          下框
        </Button>
        <Button
          size="icon"
          variant={rightCollapsed ? 'ghost' : 'secondary'}
          className="h-7 w-7"
          onClick={onToggleRight}
          title={rightCollapsed ? '展开右侧属性栏' : '折叠右侧属性栏'}
          aria-label="切换右侧属性栏"
        >
          <PanelRight className="h-3.5 w-3.5" />
        </Button>
      </div>
    </div>
  );
}
