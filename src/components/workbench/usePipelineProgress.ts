import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen, type Event } from '@tauri-apps/api/event';
import { createMessageThrottle } from '@/components/workbench/progressThrottle';
import type { PipelineMode, PipelineProgressEvent } from '@/lib/types';

export type StepKey = 'detect' | 'ocr' | 'color' | 'glossary' | 'translate' | 'inpaint' | 'typeset' | 'save';

export interface StepMetrics {
  key: StepKey;
  label: string;
  completed: number;
  inProgress: number;
  failed: number;
  total: number;
  elapsedMs: number;
}

export interface FailedPageNote {
  pageId: string;
  stage: string;
  message: string;
}

export const MAX_RECORDED_FAILURES = 300;

export interface FailureReasonSummary {
  message: string;
  count: number;
}

export interface PipelineProgressBoard {
  active: boolean;
  finished: boolean;
  canceled: boolean;
  halted: boolean;
  mode: PipelineMode;
  current: number;
  total: number;
  percent: number;
  totalElapsedMs: number;
  message: string;
  steps: StepMetrics[];
  failures: FailedPageNote[];
  failureTotal: number;
  failureSummary: FailureReasonSummary[];
}

const STEP_LABELS: Record<StepKey, string> = {
  detect: '文字检测',
  ocr: '文字识别',
  color: '颜色分析',
  glossary: '术语提取',
  translate: '文本翻译',
  inpaint: '文字修复',
  typeset: '排版渲染',
  save: '保存结果',
};

function stepsForMode(mode: PipelineMode): StepKey[] {
  switch (mode) {
    case 'detect':
      return ['detect', 'save'];
    case 'ocr_translate':
      return ['ocr', 'color', 'translate', 'save'];
    case 'translate':
      return ['translate', 'save'];
    case 'inpaint':
      return ['inpaint', 'save'];
    case 'retypeset':
      return ['typeset', 'save'];
    case 'staggered':
    case 'full':
    default:
      return ['detect', 'ocr', 'color', 'glossary', 'translate', 'inpaint', 'save'];
  }
}

export function usePipelineProgress() {
  const [board, setBoard] = useState<PipelineProgressBoard | null>(null);
  const startedAtRef = useRef<number | null>(null);
  const activeModeRef = useRef<PipelineMode>('full');
  const activeStepPagesRef = useRef<Map<StepKey, Set<string>>>(new Map());
  const doneStepPagesRef = useRef<Map<StepKey, Set<string>>>(new Map());
  const failedStepPagesRef = useRef<Map<StepKey, Set<string>>>(new Map());
  const stepElapsedRef = useRef<Map<StepKey, number>>(new Map());
  const glossaryFlagRef = useRef<{ active: number; done: number; ms: number; failed?: number }>({ active: 0, done: 0, ms: 0 });
  const failuresRef = useRef<FailedPageNote[]>([]);
  const failedKeySetRef = useRef<Set<string>>(new Set());
  const failureTotalRef = useRef(0);
  const failureReasonsRef = useRef<Map<string, number>>(new Map());

  const beginRun = useCallback((mode: PipelineMode, totalGuess = 0) => {
    startedAtRef.current = Date.now();
    activeModeRef.current = mode;
    activeStepPagesRef.current.clear();
    doneStepPagesRef.current.clear();
    failedStepPagesRef.current.clear();
    stepElapsedRef.current.clear();
    glossaryFlagRef.current = { active: 0, done: 0, ms: 0 };
    failuresRef.current = [];
    failedKeySetRef.current.clear();
    failureTotalRef.current = 0;
    failureReasonsRef.current.clear();

    const keys = stepsForMode(mode);
    setBoard({
      active: true,
      finished: false,
      canceled: false,
      halted: false,
      mode,
      current: 0,
      total: totalGuess,
      percent: 0,
      totalElapsedMs: 0,
      message: '准备流水线任务…',
      steps: keys.map((k) => ({ key: k, label: STEP_LABELS[k], completed: 0, inProgress: 0, failed: 0, total: totalGuess, elapsedMs: 0 })),
      failures: [],
      failureTotal: 0,
      failureSummary: [],
    });
  }, []);

  const handleEvent = useCallback((ev: PipelineProgressEvent) => {
    const mode = ((ev.mode as PipelineMode | null) ?? activeModeRef.current) || 'full';
    activeModeRef.current = mode;
    if (!startedAtRef.current) startedAtRef.current = Date.now();
    const isEnd = ev.stage === 'finished' || ev.stage === 'canceled' || ev.stage === 'halted';
    const total = Math.max(0, ev.total_pages);
    const current = Math.max(0, Math.min(ev.page_index, total));

    const sk = ev.step_key as StepKey | null | undefined;
    const st = ev.step_status;
    if (sk && sk in STEP_LABELS) {
      if (sk === 'glossary') {
        if (st === 'started') glossaryFlagRef.current.active = 1;
        else if (st === 'failed') glossaryFlagRef.current = { active: 0, done: 0, ms: ev.step_elapsed_ms ?? 0, failed: 1 };
        else if (st === 'done' || st === 'skipped' || st === 'pending') {
          glossaryFlagRef.current = { active: 0, done: 1, ms: ev.step_elapsed_ms ?? glossaryFlagRef.current.ms };
        }
      } else {
        const pid = ev.page_id ?? `idx-${current}`;
        const actSet = activeStepPagesRef.current.get(sk) ?? new Set<string>();
        const doneSet = doneStepPagesRef.current.get(sk) ?? new Set<string>();
        const failSet = failedStepPagesRef.current.get(sk) ?? new Set<string>();
        if (st === 'started') {
          actSet.add(pid);
        } else if (st === 'done' || st === 'skipped') {
          actSet.delete(pid);
          failSet.delete(pid);
          doneSet.add(pid);
        } else if (st === 'failed') {
          actSet.delete(pid);
          failSet.add(pid);
          const fKey = `${ev.page_id ?? pid}:${sk}`;
          if (ev.page_id && !failedKeySetRef.current.has(fKey)) {
            failedKeySetRef.current.add(fKey);
            failureTotalRef.current += 1;
            const reasonKey = ev.message.trim() || `${STEP_LABELS[sk]}失败`;
            failureReasonsRef.current.set(reasonKey, (failureReasonsRef.current.get(reasonKey) ?? 0) + 1);
            if (failuresRef.current.length < MAX_RECORDED_FAILURES) {
              failuresRef.current.push({ pageId: ev.page_id, stage: STEP_LABELS[sk], message: ev.message });
            }
          }
        }
        activeStepPagesRef.current.set(sk, actSet);
        doneStepPagesRef.current.set(sk, doneSet);
        failedStepPagesRef.current.set(sk, failSet);
        if (typeof ev.step_elapsed_ms === 'number') {
          stepElapsedRef.current.set(sk, (stepElapsedRef.current.get(sk) ?? 0) + ev.step_elapsed_ms);
        }
      }
    }

    const keys = stepsForMode(mode);
    const steps: StepMetrics[] = keys.map((k) => {
      if (k === 'glossary') {
        const g = glossaryFlagRef.current;
        return { key: k, label: STEP_LABELS[k], completed: g.done, inProgress: isEnd ? 0 : g.active, failed: g.failed ?? 0, total: 1, elapsedMs: g.ms };
      }
      const completed = doneStepPagesRef.current.get(k)?.size ?? 0;
      const inProgress = isEnd ? 0 : (activeStepPagesRef.current.get(k)?.size ?? 0);
      const failed = failedStepPagesRef.current.get(k)?.size ?? 0;
      return {
        key: k,
        label: STEP_LABELS[k],
        completed,
        inProgress,
        failed,
        total,
        elapsedMs: stepElapsedRef.current.get(k) ?? 0,
      };
    });

    const elapsed = startedAtRef.current ? Date.now() - startedAtRef.current : 0;
    const donePages = steps.find((s) => s.key === 'save')?.completed ?? current;
    let displayCurrent = isEnd ? total : Math.max(donePages, current > 0 ? current - 1 : 0);
    let percent = total > 0 ? Math.min(100, Math.round(((isEnd ? total : Math.max(donePages, current)) / total) * 100)) : 0;
    if (!isEnd && mode === 'staggered' && total > 0) {
      const stepBy = (k: StepKey) => steps.find((s) => s.key === k);
      const activeStep = steps.find((s) => s.key !== 'glossary' && s.inProgress > 0)
        ?? (sk && sk !== 'glossary' ? stepBy(sk) : undefined);
      if (activeStep) {
        displayCurrent = Math.min(total, activeStep.completed + activeStep.failed);
      }
      const frac = (k: StepKey) => {
        const s = stepBy(k);
        return s ? Math.min(1, (s.completed + s.failed) / total) : 0;
      };
      const weighted = frac('detect') * 0.15 + frac('ocr') * 0.25 + frac('inpaint') * 0.25 + frac('translate') * 0.35;
      percent = Math.min(99, Math.round(weighted * 100));
    }

    const failureSummary: FailureReasonSummary[] = Array.from(failureReasonsRef.current.entries())
      .map(([message, count]) => ({ message, count }))
      .sort((a, b) => b.count - a.count);

    setBoard({
      active: !isEnd,
      finished: isEnd,
      canceled: ev.stage === 'canceled',
      halted: ev.stage === 'halted',
      mode,
      current: displayCurrent,
      total,
      percent: isEnd ? 100 : percent,
      totalElapsedMs: elapsed,
      message: ev.message,
      steps,
      failures: [...failuresRef.current],
      failureTotal: failureTotalRef.current,
      failureSummary,
    });
  }, []);

  const markStopped = useCallback(() => {
    setBoard((cur) => (cur && cur.active ? { ...cur, active: false, finished: true } : cur));
  }, []);

  const dismiss = useCallback(() => setBoard(null), []);

  useEffect(() => {
    if (!board?.active) return;
    const id = window.setInterval(() => {
      const start = startedAtRef.current;
      if (!start) return;
      setBoard((cur) => (cur && cur.active ? { ...cur, totalElapsedMs: Date.now() - start } : cur));
    }, 500);
    return () => window.clearInterval(id);
  }, [board?.active]);

  return useMemo(() => ({ board, beginRun, handleEvent, markStopped, dismiss }), [board, beginRun, handleEvent, markStopped, dismiss]);
}

/** 进度文字的刷新间隔 */
export const PROGRESS_TEXT_THROTTLE_MS = 100;

/**
 * 订阅流水线进度事件并返回界面上的进度文字。事件是每页每步一条，长卷运行时很密集：
 * 文字按固定间隔节流后再更新，结束事件立即更新；逐条处理的逻辑交给调用方
 */
export function usePipelineProgressFeed(
  onEvent: (ev: Event<PipelineProgressEvent>) => void,
  onEnd: (ev: Event<PipelineProgressEvent>) => void,
): string | null {
  const [text, setText] = useState<string | null>(null);
  const handlersRef = useRef({ onEvent, onEnd });
  handlersRef.current = { onEvent, onEnd };
  const deliverRef = useRef(setText);
  deliverRef.current = setText;

  useEffect(() => {
    const throttle = createMessageThrottle(
      (message) => deliverRef.current(message),
      PROGRESS_TEXT_THROTTLE_MS,
      (fn, ms) => window.setTimeout(fn, ms),
      (id) => window.clearTimeout(id),
    );
    const unlistenPromise = listen<PipelineProgressEvent>('pipeline:progress', (ev) => {
      if (ev.payload.step_key === 'glossary') {
        window.dispatchEvent(new CustomEvent('glossary:progress', { detail: ev.payload }));
      }
      handlersRef.current.onEvent(ev);
      if (ev.payload.stage === 'finished' || ev.payload.stage === 'canceled' || ev.payload.stage === 'halted') {
        throttle.pushNow(ev.payload.message);
        handlersRef.current.onEnd(ev);
      } else {
        throttle.push(ev.payload.message);
      }
    });
    return () => {
      throttle.dispose();
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  return text;
}
