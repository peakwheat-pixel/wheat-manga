import { useState } from 'react';
import { Settings } from 'lucide-react';
import { Button } from '@/components/ui/Button';

interface TypesetApplyFooterProps {
  hasActivePage: boolean;
  disabled: boolean;
  onApplyToAll: (scope: 'page' | 'book', overrideManual: boolean) => void;
}

export function TypesetApplyFooter({ hasActivePage, disabled, onApplyToAll }: TypesetApplyFooterProps) {
  const [scopeMenuOpen, setScopeMenuOpen] = useState(false);
  const [applyScope, setApplyScope] = useState<'page' | 'book'>('page');
  const [overrideManual, setOverrideManual] = useState(true);

  return (
    <div className="relative pt-1">
      <div className="flex items-stretch overflow-hidden rounded-lg border border-[var(--accent)]">
        <Button
          size="sm"
          variant="primary"
          disabled={disabled || (applyScope === 'page' && !hasActivePage)}
          onClick={() => onApplyToAll(applyScope, overrideManual)}
          className="h-8 flex-1 rounded-none text-xs font-semibold"
        >
          {applyScope === 'book' ? '应用到整卷' : '应用到全部'}
        </Button>
        <button
          type="button"
          onClick={() => setScopeMenuOpen((v) => !v)}
          className="flex w-9 items-center justify-center border-l border-white/25 bg-[var(--accent)] text-white hover:bg-[var(--accent-hover)] cursor-pointer"
          title="配置应用范围与选项"
          aria-label="应用范围选项"
        >
          <Settings className="h-3.5 w-3.5" />
        </button>
      </div>

      {scopeMenuOpen && (
        <div className="mt-1.5 space-y-2 rounded-lg border border-[var(--border)] bg-[var(--bg)] p-2.5 text-[11px]">
          <div className="font-semibold text-[var(--ink)]">应用范围设置</div>
          <div className="flex gap-3">
            <label className="inline-flex items-center gap-1 cursor-pointer">
              <input type="radio" name="applyScope" checked={applyScope === 'page'} onChange={() => setApplyScope('page')} />
              仅当前页
            </label>
            <label className="inline-flex items-center gap-1 cursor-pointer">
              <input type="radio" name="applyScope" checked={applyScope === 'book'} onChange={() => setApplyScope('book')} />
              整本书全部页
            </label>
          </div>
          <label className="flex items-center gap-1.5 text-[var(--ink-secondary)] cursor-pointer">
            <input type="checkbox" checked={overrideManual} onChange={(e) => setOverrideManual(e.target.checked)} />
            覆盖已手动精修的气泡样式
          </label>
          <p className="text-[10px] text-[var(--ink-muted)]">始终严格跳过「整页已锁」和「框锁」气泡。</p>
        </div>
      )}
    </div>
  );
}
