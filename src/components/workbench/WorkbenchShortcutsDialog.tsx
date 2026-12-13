import { useEffect, useRef } from 'react';
import { Keyboard, X } from 'lucide-react';
import { Button } from '@/components/ui/Button';

interface WorkbenchShortcutsDialogProps {
  open: boolean;
  onClose: () => void;
}

const WORKBENCH_SHORTCUTS = [
  ['Ctrl+Enter', '保存当前译文、跳下一个气泡并自动聚焦译文框'],
  ['双击气泡框', '直接定位并聚焦右侧译文编辑框'],
  ['方向键 / Shift+方向键', '微调当前选中的未锁定气泡框位置'],
  ['PageUp / [', '切换到上一页'],
  ['PageDown / ]', '切换到下一页'],
  ['Alt+↑ / Shift+Tab', '聚焦上一个气泡'],
  ['Alt+↓ / Tab', '聚焦下一个气泡'],
  ['V / D / R / E / I', '切换选择 / 划框 / 还原笔刷 / 涂抹重擦 / 钉选'],
  ['Alt+滚轮', '笔刷模式下调整笔刷半径'],
  ['H / 按住 ` 键', '切换原图 / 擦除图，或按住 ` 瞬时透视原图'],
  ['0 / 1', '适应窗口居中 / 重置 100% 缩放'],
  ['Ctrl+Z / Ctrl+Y', '撤销 / 重做当前页精修操作'],
  ['Delete', '删除当前选中的未锁定气泡'],
  ['滚轮 / Space+拖拽', '缩放画布 / 平移画布'],
  ['Esc', '回到选择模式并取消待钉选状态'],
] as const;

const READER_SHORTCUTS = [
  ['← / →', '按当前阅读方向翻页（RTL / LTR）'],
  ['PageUp / PageDown / Space', '上一页 / 下一页'],
  ['Home / End', '跳到第一页 / 最后一页'],
  ['F', '进入 / 退出沉浸阅读模式'],
  ['B', '添加 / 取消当前页书签'],
  ['Esc', '退出沉浸阅读或取消问题打点'],
] as const;

export function WorkbenchShortcutsDialog({ open, onClose }: WorkbenchShortcutsDialogProps) {
  const ref = useRef<HTMLDialogElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  }, [open]);

  return (
    <dialog
      data-help-topic="p17"
      ref={ref}
      onClose={onClose}
      onClick={(e) => { if (e.target === ref.current) onClose(); }}
      className="m-auto w-full max-w-2xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-2xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center justify-between border-b border-[var(--border)] px-5 py-3.5">
        <div className="flex items-center gap-2 text-sm font-semibold">
          <Keyboard className="h-4 w-4 text-[var(--accent)]" />
          快捷键速查（工作台 & 阅读器）
        </div>
        <Button size="icon" variant="ghost" onClick={onClose} aria-label="关闭">
          <X className="h-4 w-4" />
        </Button>
      </div>

      <div className="grid gap-5 p-5 text-xs md:grid-cols-2">
        <section className="space-y-2">
          <h3 className="font-semibold text-[var(--accent)]">工作台快捷键</h3>
          <div className="space-y-1.5">
            {WORKBENCH_SHORTCUTS.map(([keys, desc]) => (
              <div key={keys} className="flex items-start justify-between gap-2 border-b border-[var(--border)]/60 pb-1.5">
                <kbd className="shrink-0 rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[11px]">{keys}</kbd>
                <span className="text-right text-[var(--ink-secondary)]">{desc}</span>
              </div>
            ))}
          </div>
        </section>

        <section className="space-y-2">
          <h3 className="font-semibold text-[var(--accent)]">阅读器快捷键</h3>
          <div className="space-y-1.5">
            {READER_SHORTCUTS.map(([keys, desc]) => (
              <div key={keys} className="flex items-start justify-between gap-2 border-b border-[var(--border)]/60 pb-1.5">
                <kbd className="shrink-0 rounded border border-[var(--border)] bg-[var(--bg)] px-1.5 py-0.5 font-mono text-[11px]">{keys}</kbd>
                <span className="text-right text-[var(--ink-secondary)]">{desc}</span>
              </div>
            ))}
          </div>
        </section>
      </div>
    </dialog>
  );
}
