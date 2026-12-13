import { useLayoutEffect, useRef, useState } from 'react';

interface PipelineNumberProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  description: string;
  onCommit: (value: number) => void;
  saveRevision?: number;
  showSlider?: boolean;
}

function precision(step: number): number {
  const decimal = String(step).split('.')[1];
  return decimal?.length ?? 0;
}

export function PipelineNumber({
  label, value, min, max, step, unit, description, onCommit, saveRevision = 0, showSlider = true,
}: PipelineNumberProps) {
  const [draft, setDraft] = useState(value);
  const [inputDraft, setInputDraft] = useState(String(value));
  const lastValue = useRef(value);
  const lastRevision = useRef(saveRevision);
  const submittedValue = useRef<number | null>(null);

  useLayoutEffect(() => {
    const valueChanged = lastValue.current !== value;
    const saveFailed = lastRevision.current !== saveRevision;
    if (valueChanged || saveFailed) {
      setDraft(value);
      setInputDraft(String(value));
      submittedValue.current = null;
    }
    lastValue.current = value;
    lastRevision.current = saveRevision;
  }, [value, saveRevision]);

  const normalize = (raw: number) => {
    const places = precision(step);
    const snapped = min + Math.round((raw - min) / step) * step;
    return Number(Math.min(max, Math.max(min, snapped)).toFixed(places));
  };

  const commit = (raw: number) => {
    const next = normalize(raw);
    setDraft(next);
    setInputDraft(String(next));
    if (next === value) {
      submittedValue.current = null;
      return;
    }
    if (submittedValue.current === next) return;
    submittedValue.current = next;
    onCommit(next);
  };

  const commitInput = () => {
    if (inputDraft === String(value)) return;
    const parsed = Number(inputDraft);
    if (!inputDraft.trim() || !Number.isFinite(parsed) || parsed < min || parsed > max) {
      setDraft(value);
      setInputDraft(String(value));
      return;
    }
    commit(parsed);
  };

  return (
    <div className="min-w-0">
      <label className="flex items-center justify-between gap-3 text-xs font-medium text-[var(--ink-secondary)]">
        <span>{label}</span>
        <span className="shrink-0 font-mono text-[var(--ink)]">{draft}{unit}</span>
      </label>
      <div className="mt-1.5 flex items-center gap-3">
        {showSlider && (
          <input
            type="range"
            aria-label={`${label}滑块`}
            min={min}
            max={max}
            step={step}
            value={draft}
            onChange={(event) => {
              const next = Number(event.target.value);
              setDraft(next);
              setInputDraft(String(next));
            }}
            onPointerUp={(event) => commit(Number(event.currentTarget.value))}
            onBlur={() => commit(draft)}
            onKeyUp={(event) => {
              if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End'].includes(event.key)) commit(draft);
            }}
            className="h-1.5 min-w-0 flex-1 cursor-pointer accent-[var(--accent)]"
          />
        )}
        <input
          type="number"
          aria-label={`${label}数值`}
          min={min}
          max={max}
          step={step}
          value={inputDraft}
          onChange={(event) => {
            const next = event.target.value;
            setInputDraft(next);
            const parsed = Number(next);
            if (next.trim() && Number.isFinite(parsed) && parsed >= min && parsed <= max) setDraft(parsed);
          }}
          onBlur={commitInput}
          onKeyDown={(event) => {
            if (event.key === 'Enter') event.currentTarget.blur();
          }}
          className="w-20 rounded-md border border-[var(--border)] bg-[var(--surface)] px-2 py-1 text-right text-xs text-[var(--ink)]"
        />
      </div>
      <p className="mt-1 text-[11px] text-[var(--ink-muted)]">{description}</p>
    </div>
  );
}
