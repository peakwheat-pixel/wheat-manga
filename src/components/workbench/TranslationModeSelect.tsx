import { useId, useRef } from 'react';
import { modes, unavailable, type TranslationMode } from '@/lib/translation';
import type { ProviderConfig } from '@/lib/types';

export function TranslationModeSelect({ provider, disabled, onChange }: {
  provider: ProviderConfig; disabled: boolean; onChange: (mode: TranslationMode) => void;
}) {
  const id = useId();
  const menu = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const selected = provider.mode ?? 'text';
  const close = () => { menu.current?.hidePopover(); trigger.current?.focus(); };
  return <>
    <button ref={trigger} type="button" aria-label="翻译方式" aria-haspopup="menu" popoverTarget={id}
      className="h-7 rounded-md border border-[var(--border)] bg-[var(--bg)] px-2 text-xs disabled:opacity-50"
      title={modes[selected][1]} disabled={disabled}
      onClick={() => {
        const rect = trigger.current!.getBoundingClientRect();
        const popup = menu.current!;
        popup.style.left = Math.max(6, Math.min(rect.left, innerWidth - 340)) + 'px';
        popup.style.top = Math.max(6, Math.min(rect.bottom + 4, innerHeight - 300)) + 'px';
        requestAnimationFrame(() => {
          if (!popup.isConnected) return;
          const active = popup.querySelector<HTMLButtonElement>('button[aria-checked=true]:not(:disabled)');
          (active ?? popup.querySelector('button'))?.focus();
        });
      }}>{modes[selected][0]} ▾</button>
    <div popover="auto" id={id} role="menu" aria-label="选择翻译方式" ref={menu}
      className="fixed inset-auto m-0 max-h-[90vh] w-[330px] max-w-[95vw] overflow-auto rounded-xl border border-[var(--border)] bg-[var(--surface)] p-1 text-[var(--ink)] shadow-xl"
      onKeyDown={(e) => {
        if (!['ArrowDown','ArrowUp','Home','End'].includes(e.key)) return;
        e.preventDefault();
        const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('button:enabled'));
        const i = items.indexOf(document.activeElement as HTMLButtonElement);
        items[e.key === 'Home' ? 0 : e.key === 'End' ? items.length - 1 : (i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
      }}>
      {(Object.keys(modes) as TranslationMode[]).map((mode) => {
        const reason = unavailable(provider, mode);
        const [name, note] = modes[mode];
        return <button type="button" key={mode} disabled={!!reason} title={reason || note}
          role="menuitemradio" aria-checked={selected === mode}
          className="block w-full rounded-lg px-3 py-2 text-left text-sm hover:bg-[var(--bg)] focus:bg-[var(--bg)] disabled:opacity-60"
          onClick={() => { close(); onChange(mode); }}>
          {selected === mode ? '✓ ' : ''}{name}{mode === 'vision_review' && !reason && ' · 推荐'}
          <span className="block text-xs text-[var(--ink-muted)]">{reason || note}</span>
        </button>;
      })}
    </div>
  </>;
}

export function summary(p: ProviderConfig) {
  const mode = p.mode ?? 'text';
  const problem = unavailable(p);
  if (problem) return problem + '，请改用文字或前往设置 → 翻译';
  const destination = p.local ? '本地服务' : '远程服务 ' + p.base_url;
  const vision = mode.startsWith('vision');
  const rounds = mode.endsWith('review') ? 2 : 1;
  const note = p.legacy_images ? ' · 旧看图配置需重新选择图文方式' :
    vision && p.capability === 'vision' ? ' · 用户指定，未实测' : '';
  return [destination, modes[mode][0], rounds + ' 轮', vision ? (rounds === 2 ? '两轮发图' : '发送预览图') : '不发送图片'].join(' · ') + note;
}
