import { Input } from '@/components/ui/Input';

export interface StyleDraft {
  fs: string;
  lh: string;
  rot: string;
  tc: string;
  sc: string;
  sw: string;
}

interface RegionStyleFieldsProps {
  draftStyle: StyleDraft;
  disabled: boolean;
  onChange: React.Dispatch<React.SetStateAction<StyleDraft>>;
  onCommit: () => void;
}

export function RegionStyleFields({ draftStyle, disabled, onChange, onCommit }: RegionStyleFieldsProps) {
  return (
    <>
      <div className="grid grid-cols-3 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字号(px)</span>
          <Input type="number" min={8} max={180} disabled={disabled} value={draftStyle.fs} placeholder="自动" onChange={(e) => onChange((s) => ({ ...s, fs: e.target.value }))} onBlur={onCommit} />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">行高</span>
          <Input type="number" step={0.05} min={0.8} max={2.5} disabled={disabled} value={draftStyle.lh} onChange={(e) => onChange((s) => ({ ...s, lh: e.target.value }))} onBlur={onCommit} />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">旋转(deg)</span>
          <Input type="number" min={-180} max={180} disabled={disabled} value={draftStyle.rot} onChange={(e) => onChange((s) => ({ ...s, rot: e.target.value }))} onBlur={onCommit} />
        </label>
      </div>

      <div className="grid grid-cols-3 gap-2">
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">字色</span>
          <input type="color" disabled={disabled} value={draftStyle.tc} onChange={(e) => onChange((s) => ({ ...s, tc: e.target.value }))} onBlur={onCommit} className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5" />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边色</span>
          <input type="color" disabled={disabled} value={draftStyle.sc} onChange={(e) => onChange((s) => ({ ...s, sc: e.target.value, sw: Number(s.sw) > 0 ? s.sw : '1.5' }))} onBlur={onCommit} className="h-8 w-full cursor-pointer rounded border border-[var(--border)] bg-transparent p-0.5" />
        </label>
        <label className="space-y-1">
          <span className="text-[var(--ink-muted)]">描边宽</span>
          <Input type="number" step={0.5} min={0} max={10} disabled={disabled} value={draftStyle.sw} onChange={(e) => onChange((s) => ({ ...s, sw: e.target.value }))} onBlur={onCommit} />
        </label>
      </div>
    </>
  );
}
