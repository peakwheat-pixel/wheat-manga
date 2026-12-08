import { useState } from 'react';
import { ChevronDown, ChevronUp, X } from 'lucide-react';
import type { PipelineProgressBoard } from '@/components/workbench/usePipelineProgress';
import type { PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface PipelineProgressPanelProps {
  board: PipelineProgressBoard;
  pages: PageItem[];
  onJumpToPageId: (pageId: string) => void;
  onDismiss: () => void;
}

function formatDuration(ms: number): string {
  if (ms <= 0) return '0.0s';
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const m = Math.floor(secs / 60);
  const s = (secs % 60).toFixed(0).padStart(2, '0');
  return `${m}m${s}s`;
}

export function PipelineProgressPanel({
  board,
  pages,
  onJumpToPageId,
  onDismiss,
}: PipelineProgressPanelProps) {
  const [expanded, setExpanded] = useState(false);

  const totalPct = board.total > 0 ? board.percent : 0;
  const pageNoMap = new Map(pages.map((p) => [p.id, p.page_index + 1]));

  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-xs shadow-xs">
      {/* 折叠态：总进度条 + 耗时 + 展开按钮 */}
      <div className="flex flex-wrap items-center gap-2.5">
        <span className="shrink-0 font-semibold text-[var(--ink)]">
          {board.active
            ? `后端正在处理（总进度 ${board.current} / ${board.total}）`
            : board.canceled
              ? `流水线已中止（${board.current} / ${board.total}）`
              : `流水线已完成（总进度 ${board.current} / ${board.total}）`}
        </span>

        <div className="h-2 min-w-36 flex-1 overflow-hidden rounded-full bg-[var(--surface-muted)]">
          <div
            className={cn(
              'h-full rounded-full transition-all duration-200',
              board.canceled ? 'bg-amber-500' : 'bg-sky-600',
              board.active && 'nm-stripe-bar',
            )}
            style={{ width: `${Math.max(board.active && totalPct === 0 ? 4 : totalPct, 0)}%` }}
          />
        </div>

        <span className="shrink-0 font-mono text-[11px] text-[var(--ink-secondary)]">
          {totalPct}% · 总耗时 {formatDuration(board.totalElapsedMs)}
        </span>

        <span className="hidden max-w-60 truncate text-[11px] text-[var(--ink-muted)] xl:inline" title={board.message}>
          {board.message}
        </span>

        <button
          type="button"
          onClick={() => setExpanded((v) => !v)}
          className="inline-flex items-center gap-0.5 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] cursor-pointer"
        >
          {expanded ? <ChevronUp className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />}
          {expanded ? '收起详情' : '步骤详情'}
        </button>

        {!board.active && (
          <button
            type="button"
            onClick={onDismiss}
            className="rounded p-0.5 text-[var(--ink-muted)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)] cursor-pointer"
            title="关闭进度条"
            aria-label="关闭进度条"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        )}
      </div>

      {/* 展开态：各阶段独立进度与耗时 */}
      {expanded && (
        <div className="mt-2.5 space-y-2 border-t border-[var(--border)] pt-2.5">
          {board.steps.map((step) => {
            const total = Math.max(1, step.total);
            const doneAndFail = Math.min(total, step.completed + step.failed);
            const waiting = Math.max(0, total - doneAndFail - step.inProgress);
            const pct = Math.min(100, Math.round(((step.completed + step.inProgress * 0.5) / total) * 100));
            const avgMs = step.completed > 0 ? Math.round(step.elapsedMs / step.completed) : 0;

            return (
              <div key={step.key} className="space-y-1">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
                  <div className="flex items-center gap-2">
                    <span className="w-16 font-semibold text-[var(--ink)]">{step.label}</span>
                    <span className="text-[var(--ink-muted)]">
                      完成 {step.completed} / {step.total} · 处理中 {step.inProgress} · 等待 {waiting}
                      {step.failed > 0 && (
                        <span className="ml-1 font-medium text-[var(--danger)]">· 失败 {step.failed}</span>
                      )}
                    </span>
                  </div>
                  <span className="font-mono text-[var(--ink-secondary)]">
                    耗时 {formatDuration(step.elapsedMs)}
                    {step.completed > 1 && avgMs > 0 ? ` (${formatDuration(avgMs)}/页)` : ''}
                  </span>
                </div>
                <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--surface-muted)]">
                  <div
                    className={cn(
                      'h-full rounded-full transition-all duration-200',
                      step.failed > 0 && step.completed === 0 ? 'bg-[var(--danger)]' : 'bg-sky-500',
                      step.inProgress > 0 && 'nm-stripe-bar',
                    )}
                    style={{ width: `${step.inProgress > 0 && pct < 5 ? 5 : pct}%` }}
                  />
                </div>
              </div>
            );
          })}

          {board.failures.length > 0 && (
            <div className="flex flex-wrap items-center gap-1.5 border-t border-[var(--border)] pt-2 text-[11px]">
              <span className="font-medium text-[var(--danger)]">失败页快捷定位：</span>
              {board.failures.map((f) => {
                const no = pageNoMap.get(f.pageId);
                return (
                  <button
                    key={`${f.pageId}-${f.stage}`}
                    type="button"
                    onClick={() => onJumpToPageId(f.pageId)}
                    title={f.message}
                    className="rounded border border-red-200 bg-[var(--danger-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--danger)] hover:bg-red-100 cursor-pointer"
                  >
                    {no ? `第 ${no} 页` : '定位'} ({f.stage})
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
