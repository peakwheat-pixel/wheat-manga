import { Columns2, Eye, FolderSearch, ImageDown, Maximize2, Rows2, Square, ZoomIn, ZoomOut } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { NumericStepperInput } from '@/components/workbench/NumericStepperInput';
import type { WorkbenchCompareMode } from '@/lib/workbenchPrefs';
import type { PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface CanvasTopBarProps {
  activePage: PageItem;
  viewMode: 'raw' | 'clean';
  compareMode: WorkbenchCompareMode;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
  zoomPct: number;
  fontSizeOffset: number | null;
  boxPaddingPx: number;
  running: boolean;
  onViewModeChange: (mode: 'raw' | 'clean') => void;
  onCompareModeChange: (mode: WorkbenchCompareMode) => void;
  onPeekRawChange: (peek: boolean) => void;
  onToggleShowText: () => void;
  onToggleShowBoxes: () => void;
  onToggleShowIssues: () => void;
  onChangeFontSizeOffset: (next: number) => void;
  onResetFontSizeOffset: () => void;
  onChangeBoxPaddingPx: (next: number) => void;
  onResetBoxPaddingPx: () => void;
  onZoomChange: (nextZoom: number) => void;
  onFitView: () => void;
  onExportCurrentPng: () => void;
  onRevealSource: () => void;
}

export function CanvasTopBar(props: CanvasTopBarProps) {
  const {
    activePage, viewMode, compareMode, showText, showBoxes, showIssues, zoomPct, fontSizeOffset, boxPaddingPx, running,
    onViewModeChange, onCompareModeChange, onPeekRawChange, onToggleShowText,
    onToggleShowBoxes, onToggleShowIssues, onChangeFontSizeOffset, onResetFontSizeOffset,
    onChangeBoxPaddingPx, onResetBoxPaddingPx, onZoomChange, onFitView, onExportCurrentPng, onRevealSource,
  } = props;

  return (
    <div className="mb-2 flex flex-wrap items-center justify-between gap-1 text-xs">
      <div className="flex flex-wrap items-center gap-1">
        {compareMode === 'single' && (
          <div className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
            {([['clean', '擦除图'], ['raw', '原图']] as const).map(([m, label]) => (
              <button
                key={m}
                type="button"
                onClick={() => onViewModeChange(m)}
                className={cn(
                  'rounded px-1.5 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
                  viewMode === m ? 'bg-[var(--accent)] text-white font-medium' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
                )}
              >
                {label}
              </button>
            ))}
          </div>
        )}

        <Button
          size="sm"
          variant="outline"
          className="h-7 px-1.5 text-[11px]"
          onPointerDown={() => onPeekRawChange(true)}
          onPointerUp={() => onPeekRawChange(false)}
          onPointerLeave={() => onPeekRawChange(false)}
          title="按住临时预览原图 (也可按快捷键 H 切换)"
        >
          <Eye className="h-3.5 w-3.5" />
          看原图
        </Button>

        <div className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
          {([
            ['single', '单画布', Square],
            ['side_by_side', '左右对照', Columns2],
            ['top_bottom', '上下对照', Rows2],
          ] as const).map(([m, label, Icon]) => (
            <button
              key={m}
              type="button"
              onClick={() => onCompareModeChange(m)}
              className={cn(
                'inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
                compareMode === m ? 'bg-[var(--accent)] text-white font-medium' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
              )}
            >
              <Icon className="h-3 w-3" />
              {label}
            </button>
          ))}
        </div>

        <div className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5">
          <button
            type="button"
            onClick={onToggleShowText}
            className={cn(
              'rounded px-1.5 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
              showText ? 'bg-[var(--surface-muted)] font-medium text-[var(--ink)]' : 'text-[var(--ink-muted)]',
            )}
          >
            译文
          </button>
          <button
            type="button"
            onClick={onToggleShowBoxes}
            className={cn(
              'rounded px-1.5 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
              showBoxes ? 'bg-[var(--surface-muted)] font-medium text-[var(--ink)]' : 'text-[var(--ink-muted)]',
            )}
          >
            气泡框
          </button>
          <button
            type="button"
            onClick={onToggleShowIssues}
            className={cn(
              'rounded px-1.5 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
              showIssues ? 'bg-[var(--surface-muted)] font-medium text-[var(--ink)]' : 'text-[var(--ink-muted)]',
            )}
          >
            问题点
          </button>
        </div>

        <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap">
          <Badge tone="accent" className="px-1.5 py-0.5 text-[11px]">译:{activePage.translate_status}</Badge>
          <Badge tone="success" className="px-1.5 py-0.5 text-[11px]">擦:{activePage.inpaint_status}</Badge>
        </span>
      </div>

      <div className="flex flex-wrap items-center gap-1">
        <NumericStepperInput
          label="气泡框"
          value={boxPaddingPx}
          min={-40}
          max={80}
          step={2}
          unit="px"
          onChange={onChangeBoxPaddingPx}
          onReset={onResetBoxPaddingPx}
          title="全局气泡框大小微调（输入数字或 +/- 步进；实时作用于气泡范围、自动字号、阅读器与导出；点击「气泡框」归零）"
        />
        {fontSizeOffset !== null && <NumericStepperInput
          label="字号"
          value={fontSizeOffset}
          min={-20}
          max={20}
          step={1}
          unit="px"
          onChange={onChangeFontSizeOffset}
          onReset={onResetFontSizeOffset}
          title="全局字号快速微调（输入数字或 +/- 步进；点击「字号」归零）"
        />}
        <Button size="sm" variant="ghost" className="h-7 w-7 p-0" onClick={() => onZoomChange((zoomPct - 15) / 100)} aria-label="缩小">
          <ZoomOut className="h-3.5 w-3.5" />
        </Button>
        <button
          type="button"
          onClick={() => onZoomChange(1)}
          className="min-w-10 text-center font-mono text-[11px] text-[var(--ink-secondary)] hover:text-[var(--ink)] cursor-pointer"
          title="点击重置为 100%"
        >
          {zoomPct}%
        </button>
        <Button size="sm" variant="ghost" className="h-7 w-7 p-0" onClick={() => onZoomChange((zoomPct + 15) / 100)} aria-label="放大">
          <ZoomIn className="h-3.5 w-3.5" />
        </Button>
        <Button size="sm" variant="ghost" className="h-7 w-7 p-0" onClick={onFitView} title="适应窗口">
          <Maximize2 className="h-3.5 w-3.5" />
        </Button>
        <Button size="sm" variant="outline" className="h-7 px-2 text-[11px]" disabled={running} onClick={onExportCurrentPng} title="光栅化导出当前页 PNG">
          <ImageDown className="h-3.5 w-3.5" />
          导出PNG
        </Button>
        <Button size="sm" variant="ghost" className="h-7 px-2 text-[11px]" onClick={onRevealSource} title="打开原图所在文件夹">
          <FolderSearch className="h-3.5 w-3.5" />
          原图
        </Button>
      </div>
    </div>
  );
}
