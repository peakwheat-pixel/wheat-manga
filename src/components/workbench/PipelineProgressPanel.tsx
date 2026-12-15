import { useEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronUp, X } from 'lucide-react';
import { formatDuration, PipelineStepCard } from '@/components/workbench/PipelineStepCard';
import type { PipelineProgressBoard } from '@/components/workbench/usePipelineProgress';
import type { PageItem } from '@/lib/types';
import { cn } from '@/lib/utils';

const INITIAL_VISIBLE_FAILURES = 100;

interface PipelineProgressPanelProps {
  board: PipelineProgressBoard;
  pages: PageItem[];
  onJumpToPageId: (pageId: string) => void;
  onDismiss: () => void;
}

export function PipelineProgressPanel({
  board,
  pages,
  onJumpToPageId,
  onDismiss,
}: PipelineProgressPanelProps) {
  const [expanded, setExpanded] = useState(false);
  const [showAllFailures, setShowAllFailures] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!expanded) return;
    const onMouseDown = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setExpanded(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setExpanded(false);
    };
    document.addEventListener('mousedown', onMouseDown);
    document.addEventListener('keydown', onKeyDown);
    return () => {
      document.removeEventListener('mousedown', onMouseDown);
      document.removeEventListener('keydown', onKeyDown);
    };
  }, [expanded]);

  const totalPct = board.total > 0 ? board.percent : 0;
  const pageNoMap = new Map(pages.map((p) => [p.id, p.page_index + 1]));
  const failureTotal = board.failureTotal ?? board.failures.length;
  const failureSummary = board.failureSummary ?? [];
  const visibleFailures = showAllFailures ? board.failures : board.failures.slice(0, INITIAL_VISIBLE_FAILURES);
  const activeStepLabel = board.steps.find((s) => s.inProgress > 0)?.label ?? '后端处理中';

  const statusDotClass = board.active
    ? 'bg-sky-500 animate-pulse'
    : board.halted || board.canceled
      ? 'bg-amber-500'
      : failureTotal > 0
        ? 'bg-[var(--danger)]'
        : 'bg-emerald-500';

  return (
    <div ref={containerRef} className="relative z-30">
      {/* 极简单行瘦身条 */}
      <div className="flex flex-wrap items-center gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface)] px-3 py-1.5 text-xs shadow-xs">
        <span className="inline-flex shrink-0 items-center gap-1.5 font-semibold text-[var(--ink)]">
          <span className={cn('h-2 w-2 rounded-full', statusDotClass)} />
          {board.active ? (
            <>
              <span>{activeStepLabel}</span>
              <span className="font-mono text-[11px] font-normal text-[var(--ink-secondary)]">
                {board.current} / {board.total}
              </span>
            </>
          ) : board.halted ? (
            <span>流水线已自动暂停（{board.current} / {board.total}）</span>
          ) : board.canceled ? (
            <span>流水线已中止（{board.current} / {board.total}）</span>
          ) : (
            <span>流水线已完成（{board.current} / {board.total}）</span>
          )}
        </span>

        <div className="h-1.5 min-w-24 flex-1 overflow-hidden rounded-full bg-[var(--surface-muted)]">
          <div
            className={cn(
              'h-full rounded-full transition-all duration-200',
              board.canceled || board.halted ? 'bg-amber-500' : 'bg-sky-600',
              board.active && 'nm-stripe-bar',
            )}
            style={{ width: `${Math.max(board.active && totalPct === 0 ? 4 : totalPct, 0)}%` }}
          />
        </div>

        <span className="shrink-0 font-mono text-[11px] text-[var(--ink-secondary)]">
          {totalPct}% · 耗时 {formatDuration(board.totalElapsedMs)}
        </span>

        <span className="hidden max-w-56 truncate text-[11px] text-[var(--ink-muted)] lg:inline" title={board.message}>
          {board.message}
        </span>

        {failureTotal > 0 && (
          <button
            type="button"
            onClick={() => setExpanded((v) => !v)}
            className="shrink-0 rounded-full bg-[var(--danger-soft)] px-2 py-0.5 text-[11px] font-semibold text-[var(--danger)] hover:bg-red-100 cursor-pointer"
          >
            失败 {failureTotal}
          </button>
        )}

        <button
          type="button"
          aria-expanded={expanded}
          onClick={() => setExpanded((v) => !v)}
          className="inline-flex shrink-0 items-center gap-0.5 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-0.5 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] cursor-pointer"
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

      {/* 右上角悬浮详情弹层（绝不挤占下方画布高度） */}
      {expanded && (
        <div
          role="region"
          aria-label="各阶段执行详情"
          className="absolute right-0 top-[calc(100%+6px)] z-40 w-full max-w-[540px] rounded-xl border border-[var(--border)] bg-[var(--surface)] p-3 shadow-xl"
        >
          <div className="mb-2 flex items-center justify-between gap-2 border-b border-[var(--border)]/70 pb-1.5 text-xs">
            <div className="flex items-center gap-2">
              <span className="font-semibold text-[var(--ink)]">各阶段执行详情</span>
              <span className="rounded bg-sky-500/10 px-1.5 py-0.5 text-[11px] font-medium text-sky-700">
                悬浮查看 · 不占画布
              </span>
            </div>
            <button
              type="button"
              onClick={() => setExpanded(false)}
              className="rounded p-0.5 text-[var(--ink-muted)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)] cursor-pointer"
              aria-label="收起悬浮详情"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>

          <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2">
            {board.steps.map((step) => (
              <PipelineStepCard key={step.key} step={step} />
            ))}
          </div>

          {(board.halted || failureTotal > 0 || board.failures.length > 0) && (
            <div className="mt-2.5 space-y-1.5 border-t border-[var(--border)] pt-2 text-[11px]">
              {board.halted && (
                <div className="rounded border border-amber-300 bg-amber-50 px-2 py-1 text-amber-900">
                  {board.message}
                </div>
              )}
              {(failureTotal > 0 || board.failures.length > 0) && (
                <div className="space-y-1.5 rounded-lg border border-red-200/80 bg-[var(--danger-soft)]/35 p-2">
                  {failureSummary.length > 0 && (
                    <div className="space-y-0.5 text-[var(--danger)]">
                      <div className="font-medium">失败原因汇总（共 {failureTotal} 处）：</div>
                      {failureSummary.slice(0, 3).map((item) => (
                        <div key={item.message} className="truncate pl-2" title={item.message}>
                          · {item.count} 处：{item.message}
                        </div>
                      ))}
                    </div>
                  )}
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="font-medium text-[var(--danger)]">
                      失败页快捷定位
                      {failureTotal > board.failures.length
                        ? `（共 ${failureTotal} 处失败，仅保留前 ${board.failures.length} 条快捷定位）`
                        : `（${board.failures.length} 条）`}
                    </span>
                    {board.failures.length > INITIAL_VISIBLE_FAILURES && (
                      <button
                        type="button"
                        onClick={() => setShowAllFailures((v) => !v)}
                        className="rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 text-[11px] text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] cursor-pointer"
                      >
                        {showAllFailures ? `收起至前 ${INITIAL_VISIBLE_FAILURES}` : `展开全部 (${board.failures.length})`}
                      </button>
                    )}
                  </div>
                  <div className="max-h-36 overflow-y-auto rounded border border-[var(--border)] bg-[var(--bg)] p-1.5">
                    <div className="flex flex-wrap items-center gap-1.5">
                      {visibleFailures.map((f) => {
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
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
