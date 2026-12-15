import type { StepMetrics } from '@/components/workbench/usePipelineProgress';
import { cn } from '@/lib/utils';

export function formatDuration(ms: number): string {
  if (ms <= 0) return '0.0s';
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const m = Math.floor(secs / 60);
  const s = (secs % 60).toFixed(0).padStart(2, '0');
  return `${m}m${s}s`;
}

/** 紧凑单阶段进度卡：用于进度栏悬浮弹层的 2 列状态网格 */
export function PipelineStepCard({ step }: { step: StepMetrics }) {
  const total = Math.max(1, step.total);
  const pct = Math.min(100, Math.round(((step.completed + step.inProgress * 0.5) / total) * 100));
  const avgMs = step.completed > 0 ? Math.round(step.elapsedMs / step.completed) : 0;
  const isRunning = step.inProgress > 0;
  const isFailedOnly = !isRunning && step.failed > 0 && step.completed === 0;
  const isDone = !isRunning && step.completed > 0;
  const isIdle = !isRunning && step.completed === 0 && step.failed === 0;

  const dotClass = isRunning
    ? step.failed > 0
      ? 'bg-[var(--danger)] animate-pulse'
      : 'bg-sky-500 animate-pulse'
    : isFailedOnly
      ? 'bg-[var(--danger)]'
      : isDone
        ? 'bg-emerald-500'
        : 'bg-[var(--ink-muted)]/40';

  const barClass = isFailedOnly
    ? 'bg-[var(--danger)]'
    : isRunning
      ? 'bg-sky-500 nm-stripe-bar'
      : isDone
        ? 'bg-emerald-500'
        : 'bg-[var(--ink-muted)]/20';

  return (
    <div
      className={cn(
        'rounded-lg border px-2.5 py-1.5 transition',
        isRunning
          ? 'border-sky-500/45 bg-sky-500/5'
          : isFailedOnly
            ? 'border-red-300/70 bg-[var(--danger-soft)]/50'
            : 'border-[var(--border)] bg-[var(--bg)]',
        isIdle && 'opacity-60',
      )}
    >
      <div className="flex items-center justify-between gap-1.5 text-[11px]">
        <div className="flex min-w-0 items-center gap-1.5 font-medium text-[var(--ink)]">
          <span className={cn('h-1.5 w-1.5 shrink-0 rounded-full', dotClass)} />
          <span className="truncate">{step.label}</span>
          {step.failed > 0 && (
            <span className="shrink-0 rounded bg-[var(--danger-soft)] px-1 py-0 text-[10px] font-semibold text-[var(--danger)]">
              失 {step.failed}
            </span>
          )}
        </div>
        <span
          className="shrink-0 font-mono text-[10px] text-[var(--ink-secondary)]"
          title={step.completed > 1 && avgMs > 0 ? `平均 ${formatDuration(avgMs)}/页` : undefined}
        >
          {formatDuration(step.elapsedMs)}
        </span>
      </div>
      <div className="mt-1 flex items-center gap-2">
        <div className="h-1 flex-1 overflow-hidden rounded-full bg-[var(--surface-muted)]">
          <div
            className={cn('h-full rounded-full transition-all duration-200', barClass)}
            style={{ width: `${isRunning && pct < 8 ? 12 : pct}%` }}
          />
        </div>
        <span className="shrink-0 font-mono text-[10px] text-[var(--ink-muted)]">
          {step.completed}/{step.total}
        </span>
      </div>
    </div>
  );
}
