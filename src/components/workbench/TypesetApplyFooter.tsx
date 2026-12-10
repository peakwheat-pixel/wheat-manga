import { useEffect, useState } from 'react';
import { Settings } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { api } from '@/lib/tauri';

interface TypesetApplyFooterProps {
  /** 当前选中的书：整卷确认框按它预先统计会改写的气泡数 */
  bookId: string | null;
  hasActivePage: boolean;
  disabled: boolean;
  onApplyToAll: (scope: 'page' | 'book', overrideManual: boolean) => void;
}

/** 整卷确认框里的影响范围统计：还在统计、统计失败，或后端给出的页数与气泡数 */
type TargetCount = { pages: number; regions: number } | 'loading' | 'failed';

export function TypesetApplyFooter({ bookId, hasActivePage, disabled, onApplyToAll }: TypesetApplyFooterProps) {
  const [scopeMenuOpen, setScopeMenuOpen] = useState(false);
  const [applyScope, setApplyScope] = useState<'page' | 'book'>('page');
  // 默认不覆盖：手动调过样式的气泡不会被一次点击改写
  const [overrideManual, setOverrideManual] = useState(false);
  const [bookConfirmOpen, setBookConfirmOpen] = useState(false);
  const [targetCount, setTargetCount] = useState<TargetCount>('loading');

  // 确认框打开期间按当前的书与「是否覆盖手动精修」向后端要一次只读统计，口径与随后真正改写的完全相同
  useEffect(() => {
    if (!bookConfirmOpen || !bookId) return;
    let stale = false;
    api.countTypesetTargets({ book_id: bookId, page_id: null, override_manual: overrideManual })
      .then((count) => {
        if (!stale) setTargetCount(count);
      })
      .catch((err) => {
        console.warn('[TypesetApplyFooter] 统计会改写的气泡数失败', err);
        if (!stale) setTargetCount('failed');
      });
    return () => {
      stale = true;
    };
  }, [bookConfirmOpen, bookId, overrideManual]);

  const openBookConfirm = () => {
    setTargetCount(bookId ? 'loading' : 'failed');
    setBookConfirmOpen(true);
  };

  // 统计完成前显示「正在统计」，统计失败则退回「完成后的提示里给出数量」
  const targetLine =
    targetCount === 'loading'
      ? '正在统计会改写的气泡数量…'
      : targetCount === 'failed'
        ? '未能预先统计会改写的气泡数量，实际数量会在完成后的提示中给出。'
        : targetCount.regions === 0
          ? '按当前设置没有会被改写的气泡。'
          : `将改写 ${targetCount.pages} 页共 ${targetCount.regions} 个气泡。`;

  return (
    <div className="relative pt-1">
      <div className="flex items-stretch overflow-hidden rounded-lg border border-[var(--accent)]">
        <Button
          size="sm"
          variant="primary"
          disabled={disabled || (applyScope === 'page' && !hasActivePage)}
          onClick={() => {
            // 整卷会改写全书的气泡，先确认并显示会改写的数量；当前页可以撤销，直接应用
            if (applyScope === 'book') openBookConfirm();
            else onApplyToAll('page', overrideManual);
          }}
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

      <ConfirmDialog
        open={bookConfirmOpen}
        title="应用到整卷"
        description={[
          '将把当前排版设置应用到整本书的全部页面，始终跳过「整页已锁」和「框锁」气泡。',
          overrideManual
            ? '已勾选「覆盖已手动精修的气泡样式」：未加锁的手动精修气泡，样式会被改写。'
            : '已手动精修的气泡不会被改动。',
          targetLine,
        ].join('\n')}
        confirmLabel="应用到整卷"
        destructive
        confirmDisabled={targetCount === 'loading'}
        onConfirm={() => { setBookConfirmOpen(false); onApplyToAll('book', overrideManual); }}
        onCancel={() => setBookConfirmOpen(false)}
      />
    </div>
  );
}
