import { useEffect, useMemo, useRef, useState } from 'react';
import { ChevronDown, Search } from 'lucide-react';
import {
  BUILTIN_SYSTEM_FAMILIES,
  customFontCssFamily,
  ensureCustomFontLoaded,
  systemFontCssFamily,
} from '@/lib/fontLoader';
import { fontDisplayName } from '@/lib/fontFamily';
import type { FontItem } from '@/lib/types';
import { cn } from '@/lib/utils';

interface FontPickerProps {
  value: string | null;
  fonts: FontItem[];
  disabled?: boolean;
  alignRight?: boolean;
  emptyLabel?: string;
  onChange: (nextFamily: string | null) => Promise<void> | void;
  /** 外置字体加载失败时用来提示；不传则只是不应用 */
  onNotify?: (kind: 'info' | 'error', text: string) => void;
}

export function FontPicker({ value, fonts, disabled = false, alignRight = false, emptyLabel, onChange, onNotify }: FontPickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener('pointerdown', onDown);
    return () => window.removeEventListener('pointerdown', onDown);
  }, [open]);

  const customFonts = useMemo(() => fonts.filter((f) => f.source === 'custom'), [fonts]);
  const systemFonts = useMemo(() => fonts.filter((f) => f.source === 'system'), [fonts]);

  const displayLabel = useMemo(() => {
    if (!value) return emptyLabel ?? '自动字体策略（外置优先）';
    const custom = customFonts.find((f) => customFontCssFamily(f) === value || f.filename === value || f.name === value);
    if (custom) return `${custom.name} (外置)`;
    const sys = systemFonts.find((f) => systemFontCssFamily(f) === value);
    return sys ? fontDisplayName(sys) : value;
  }, [value, customFonts, systemFonts]);

  const q = query.trim().toLowerCase();
  const filteredCustom = useMemo(
    () => customFonts.filter((f) => !q || f.name.toLowerCase().includes(q) || f.filename.toLowerCase().includes(q)),
    [customFonts, q],
  );
  const filteredBuiltin = useMemo(
    () => BUILTIN_SYSTEM_FAMILIES.filter((fam) => !q || fam.toLowerCase().includes(q)),
    [q],
  );
  const filteredSystem = useMemo(
    () => systemFonts.filter((f) => !q || f.name.toLowerCase().includes(q) || f.filename.toLowerCase().includes(q)),
    [systemFonts, q],
  );

  const pickCustom = async (f: FontItem) => {
    const loaded = await ensureCustomFontLoaded(f).then(() => true, () => false);
    setOpen(false);
    // 加载失败就不写入：否则设置里记着这个字体，画面却悄悄回退成默认字体
    if (!loaded) {
      onNotify?.('error', `外置字体「${f.name}」加载失败，没有应用。请检查 fonts/ 目录里的字体文件`);
      return;
    }
    await onChange(customFontCssFamily(f));
  };

  const pickFamily = async (fam: string | null) => {
    setOpen(false);
    await onChange(fam);
  };

  return (
    <div ref={wrapRef} className="relative">
      <button
        type="button"
        disabled={disabled}
        onClick={() => setOpen((v) => !v)}
        className="flex h-8 w-full items-center justify-between gap-1.5 rounded-md border border-[var(--border)] bg-[var(--surface)] px-2 text-left text-xs text-[var(--ink)] hover:bg-[var(--surface-muted)] disabled:opacity-50 cursor-pointer"
        title={displayLabel}
      >
        <span className="truncate">{displayLabel}</span>
        <ChevronDown className="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
      </button>

      {open && (
        <div className={cn('absolute z-40 mt-1 w-64 max-w-[80vw] rounded-lg border border-[var(--border)] bg-[var(--surface)] p-1.5 shadow-xl', alignRight ? 'right-0' : 'left-0')}>
          <div className="mb-1.5 flex items-center gap-1 rounded border border-[var(--border)] bg-[var(--bg)] px-2 py-1">
            <Search className="h-3 w-3 text-[var(--ink-muted)]" />
            <input
              type="text"
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索字体名..."
              className="w-full bg-transparent text-xs text-[var(--ink)] outline-none"
            />
          </div>

          <div className="max-h-56 space-y-1 overflow-y-auto text-xs">
            <button
              type="button"
              onClick={() => void pickFamily(null)}
              className={cn(
                'flex w-full items-center justify-between rounded px-2 py-1 text-left cursor-pointer',
                !value ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]' : 'hover:bg-[var(--surface-muted)]',
              )}
            >
              <span>跟随自动字体策略（默认）</span>
            </button>

            {filteredCustom.length > 0 && (
              <div>
                <div className="px-2 py-0.5 text-[10px] font-semibold text-[var(--ink-muted)]">外置字体 (fonts/)</div>
                {filteredCustom.map((f) => {
                  const fam = customFontCssFamily(f);
                  return (
                    <button
                      key={f.filename}
                      type="button"
                      onClick={() => void pickCustom(f)}
                      style={{ fontFamily: `"${fam}", sans-serif` }}
                      className={cn(
                        'flex w-full items-center justify-between rounded px-2 py-1 text-left cursor-pointer',
                        value === fam ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]' : 'hover:bg-[var(--surface-muted)]',
                      )}
                    >
                      <span className="truncate">{f.name}</span>
                      <span className="ml-1 shrink-0 text-[10px] uppercase text-[var(--ink-muted)]">{f.format}</span>
                    </button>
                  );
                })}
              </div>
            )}

            {filteredBuiltin.length > 0 && (
              <div>
                <div className="px-2 py-0.5 text-[10px] font-semibold text-[var(--ink-muted)]">常用中文漫画字体</div>
                {filteredBuiltin.map((fam) => (
                  <button
                    key={fam}
                    type="button"
                    onClick={() => void pickFamily(fam)}
                    style={{ fontFamily: `"${fam}", sans-serif` }}
                    className={cn(
                      'flex w-full rounded px-2 py-1 text-left cursor-pointer',
                      value === fam ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]' : 'hover:bg-[var(--surface-muted)]',
                    )}
                  >
                    {fam}
                  </button>
                ))}
              </div>
            )}

            {filteredSystem.length > 0 && (
              <div>
                <div className="px-2 py-0.5 text-[10px] font-semibold text-[var(--ink-muted)]">系统字体 ({filteredSystem.length})</div>
                {filteredSystem.slice(0, 80).map((f) => {
                  const fam = systemFontCssFamily(f);
                  return (
                    <button
                      key={f.filename}
                      type="button"
                      onClick={() => void pickFamily(fam)}
                      style={{ fontFamily: `"${fam}", sans-serif` }}
                      className={cn(
                        'flex w-full truncate rounded px-2 py-1 text-left cursor-pointer',
                        value === fam ? 'bg-[var(--accent-soft)] font-medium text-[var(--accent)]' : 'hover:bg-[var(--surface-muted)]',
                      )}
                    >
                      {fontDisplayName(f)}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
