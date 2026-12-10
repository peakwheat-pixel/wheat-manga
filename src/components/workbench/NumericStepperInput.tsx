import { useEffect, useState } from 'react';
import { resolveStepperInput } from '@/components/workbench/numericInput';
import { cn } from '@/lib/utils';

interface NumericStepperInputProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  /** 键入的值取整到整数；小数字段传 false */
  integer?: boolean;
  showSign?: boolean;
  unit?: string;
  onChange: (next: number) => void;
  onReset: () => void;
  title?: string;
}

/** 紧凑型数值步进与直接输入控件（支持 [-]/[+] 步进、直接键入数字与点击标签归零） */
export function NumericStepperInput({
  label,
  value,
  min,
  max,
  step = 1,
  integer = true,
  showSign = true,
  unit = '',
  onChange,
  onReset,
  title,
}: NumericStepperInputProps) {
  const [draft, setDraft] = useState(String(value));
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    if (!editing) {
      setDraft(showSign && value > 0 ? `+${value}` : String(value));
    }
  }, [value, editing, showSign]);

  const commit = (raw: string) => {
    setEditing(false);
    const parsed = resolveStepperInput(raw, min, max, integer);
    // 清空或输入的不是数字：保持原值
    if (parsed === null) {
      setDraft(showSign && value > 0 ? `+${value}` : String(value));
      return;
    }
    setDraft(showSign && parsed > 0 ? `+${parsed}` : String(parsed));
    if (parsed !== value) onChange(parsed);
  };

  return (
    <div
      className="flex items-center rounded-md border border-[var(--border)] bg-[var(--bg)] p-0.5"
      title={title}
    >
      <button
        type="button"
        onClick={() => onChange(Math.max(min, value - step))}
        disabled={value <= min}
        className="rounded px-1.5 py-0.5 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] disabled:opacity-40 cursor-pointer"
        aria-label={`${label}减 ${step}`}
      >
        -
      </button>
      <button
        type="button"
        onClick={onReset}
        className={cn(
          'rounded px-1 py-0.5 text-[11px] whitespace-nowrap cursor-pointer',
          value !== 0 ? 'font-semibold text-[var(--accent)]' : 'text-[var(--ink-secondary)] hover:text-[var(--ink)]',
        )}
        title={`点击重置${label}为 0`}
      >
        {label}
      </button>
      <input
        type="text"
        inputMode="numeric"
        value={draft}
        aria-label={`${label}数值`}
        onFocus={(e) => {
          setEditing(true);
          setDraft(String(value));
          e.currentTarget.select();
        }}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={(e) => commit(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            commit(e.currentTarget.value);
            e.currentTarget.blur();
          } else if (e.key === 'Escape') {
            setEditing(false);
            setDraft(showSign && value > 0 ? `+${value}` : String(value));
            e.currentTarget.blur();
          } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            onChange(Math.min(max, value + step));
          } else if (e.key === 'ArrowDown') {
            e.preventDefault();
            onChange(Math.max(min, value - step));
          }
        }}
        className={cn(
          'w-10 rounded bg-transparent px-0.5 py-0.5 text-center font-mono text-[11px] focus:bg-[var(--surface)] focus:outline-1 focus:outline-[var(--accent)]',
          value !== 0 ? 'font-semibold text-[var(--accent)]' : 'text-[var(--ink)]',
        )}
      />
      {unit && <span className="pr-0.5 text-[10px] text-[var(--ink-muted)]">{unit}</span>}
      <button
        type="button"
        onClick={() => onChange(Math.min(max, value + step))}
        disabled={value >= max}
        className="rounded px-1.5 py-0.5 text-[11px] font-medium text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] disabled:opacity-40 cursor-pointer"
        aria-label={`${label}加 ${step}`}
      >
        +
      </button>
    </div>
  );
}
