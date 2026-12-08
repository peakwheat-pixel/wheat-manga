import { Minus, Plus, RotateCcw, X } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';

export interface StyleDraft {
  fs: string;
  lh: string;
  ls: string;
  rot: string;
  tc: string;
  sc: string;
  sw: string;
  bg: string | null;
}

interface RegionStyleFieldsProps {
  draftStyle: StyleDraft;
  disabled: boolean;
  onChange: (updater: (s: StyleDraft) => StyleDraft) => void;
  onCommit: () => void;
}

export function RegionStyleFields({ draftStyle, disabled, onChange, onCommit }: RegionStyleFieldsProps) {
  const stepFontSize = (delta: number) => {
    onChange((s) => {
      const base = s.fs.trim() ? Number(s.fs) : 24;
      const next = Math.min(180, Math.max(8, (Number.isFinite(base) ? base : 24) + delta));
      return { ...s, fs: String(Math.round(next)) };
    });
  };

  return (
    <div className="space-y-2.5">
      <div className="grid grid-cols-2 gap-2">
        <div className="space-y-1">
          <div className="flex items-center justify-between">
            <span className="text-[var(--ink-muted)]">字号(px)</span>
            <button
              type="button"
              disabled={disabled || !draftStyle.fs}
              onClick={() => onChange((s) => ({ ...s, fs: '' }))}
              className="inline-flex items-center gap-0.5 text-[11px] text-[var(--accent)] hover:underline disabled:opacity-40 cursor-pointer"
              title="重置为自动字号"
            >
              <RotateCcw className="h-2.5 w-2.5" />
              自动
            </button>
          </div>
          <div className="flex items-center gap-1">
            <Button size="icon" variant="outline" className="h-8 w-7 shrink-0" disabled={disabled} onClick={() => stepFontSize(-2)} title="字号 -2px">
              <Minus className="h-3 w-3" />
            </Button>
            <Input
              type="number"
              min={8}
              max={180}
              disabled={disabled}
              value={draftStyle.fs}
              placeholder="自动"
              onChange={(e) => onChange((s) => ({ ...s, fs: e.target.value }))}
              onBlur={onCommit}
              className="text-center"
            />
            <Button size="icon" variant="outline" className="h-8 w-7 shrink-0" disabled={disabled} onClick={() => stepFontSize(2)} title="字号 +2px">
              <Plus className="h-3 w-3" />
            </Button>
          </div>
        </div>

        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">行高</span>
          <Input
            type="number"
            step={0.05}
            min={0.8}
            max={2.5}
            disabled={disabled}
            value={draftStyle.lh}
            onChange={(e) => onChange((s) => ({ ...s, lh: e.target.value }))}
            onBlur={onCommit}
          />
        </label>

        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字距(em)</span>
          <Input
            type="number"
            step={0.05}
            min={-0.2}
            max={1}
            disabled={disabled}
            value={draftStyle.ls}
            onChange={(e) => onChange((s) => ({ ...s, ls: e.target.value }))}
            onBlur={onCommit}
          />
        </label>

        <label className="space-y-1">
          <div className="flex items-center justify-between">
            <span className="text-[var(--ink-muted)]">旋转(deg)</span>
            <button
              type="button"
              disabled={disabled || Number(draftStyle.rot) === 0}
              onClick={() => onChange((s) => ({ ...s, rot: '0' }))}
              className="inline-flex items-center gap-0.5 text-[11px] text-[var(--accent)] hover:underline disabled:opacity-40 cursor-pointer"
              title="重置旋转为 0°"
            >
              <RotateCcw className="h-2.5 w-2.5" />
              置 0
            </button>
          </div>
          <Input
            type="number"
            min={-180}
            max={180}
            disabled={disabled}
            value={draftStyle.rot}
            onChange={(e) => onChange((s) => ({ ...s, rot: e.target.value }))}
            onBlur={onCommit}
          />
        </label>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字色</span>
          <input
            type="color"
            disabled={disabled}
            value={draftStyle.tc}
            onChange={(e) => onChange((s) => ({ ...s, tc: e.target.value }))}
            onBlur={onCommit}
            className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
          />
        </label>

        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边宽</span>
          <Input
            type="number"
            step={0.5}
            min={0}
            max={10}
            disabled={disabled}
            value={draftStyle.sw}
            onChange={(e) => onChange((s) => ({ ...s, sw: e.target.value }))}
            onBlur={onCommit}
          />
        </label>

        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边色</span>
          <input
            type="color"
            disabled={disabled}
            value={draftStyle.sc}
            onChange={(e) => onChange((s) => ({ ...s, sc: e.target.value, sw: Number(s.sw) > 0 ? s.sw : '1.5' }))}
            onBlur={onCommit}
            className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
          />
        </label>

        <div className="space-y-1">
          <span className="text-[var(--ink-muted)]">底色/填充色</span>
          <div className="flex items-center gap-1">
            <input
              type="color"
              disabled={disabled}
              value={draftStyle.bg ?? '#ffffff'}
              onChange={(e) => onChange((s) => ({ ...s, bg: e.target.value }))}
              onBlur={onCommit}
              className="h-8 flex-1 cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5"
              title={draftStyle.bg ? `当前底色 ${draftStyle.bg}` : '未设置底色，点击选择'}
            />
            <Button
              size="icon"
              variant="outline"
              disabled={disabled || !draftStyle.bg}
              onClick={() => onChange((s) => ({ ...s, bg: null }))}
              title="清除底色"
              className="h-8 w-8 shrink-0"
            >
              <X className="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
