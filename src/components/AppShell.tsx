import type { ReactNode } from 'react';
import { BookOpen, Library, Settings, Sparkles } from 'lucide-react';
import type { AppInfo, NavTab } from '@/lib/types';
import { cn } from '@/lib/utils';

interface AppShellProps {
  activeTab: NavTab;
  onTabChange: (tab: NavTab) => void;
  appInfo: AppInfo | null;
  toast: { kind: 'info' | 'error'; text: string } | null;
  onDismissToast: () => void;
  children: ReactNode;
}

const NAV_ITEMS: { id: NavTab; label: string; icon: typeof Library }[] = [
  { id: 'bookshelf', label: '书架', icon: Library },
  { id: 'workbench', label: '工作台', icon: Sparkles },
  { id: 'reader', label: '阅读器', icon: BookOpen },
  { id: 'settings', label: '设置', icon: Settings },
];

export function AppShell({
  activeTab,
  onTabChange,
  appInfo,
  toast,
  onDismissToast,
  children,
}: AppShellProps) {
  return (
    <div className="flex h-screen w-screen overflow-hidden bg-[var(--bg)] text-[var(--ink)]">
      <aside className="flex w-52 shrink-0 flex-col border-r border-[var(--border)] bg-[var(--surface)] px-3 py-4">
        <div className="mb-6 px-2">
          <div className="text-base font-bold tracking-tight text-[var(--ink)]">New Manga v2</div>
          <div
            className="mt-0.5 text-xs text-[var(--ink-muted)]"
            title={appInfo?.vram_budget_note}
          >
            {appInfo?.cuda_status_message ??
              (appInfo?.cuda_enabled ? 'GPU CUDA 已启用' : '纯 CPU 底座模式')}
          </div>
        </div>

        <nav className="flex flex-1 flex-col gap-1">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => onTabChange(item.id)}
                className={cn(
                  'flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm font-medium transition-colors cursor-pointer',
                  active
                    ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                    : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)]',
                )}
              >
                <Icon className="h-4 w-4" />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="mt-auto border-t border-[var(--border)] px-2 pt-3 text-xs text-[var(--ink-muted)]">
          <div>版本 v{appInfo?.version ?? '0.1.0'}</div>
          <div className="mt-0.5 truncate" title={appInfo?.data_root}>
            {appInfo?.is_portable ? '便携模式' : '标准数据目录'}
          </div>
        </div>
      </aside>

      <main className="relative flex flex-1 flex-col overflow-hidden">
        {toast && (
          <div
            className={cn(
              'mx-6 mt-4 flex items-center justify-between rounded-lg border px-4 py-2.5 text-sm shadow-xs',
              toast.kind === 'error'
                ? 'border-red-200 bg-[var(--danger-soft)] text-[var(--danger)]'
                : 'border-emerald-200 bg-[var(--success-soft)] text-[var(--success)]',
            )}
          >
            <span>{toast.text}</span>
            <button
              type="button"
              onClick={onDismissToast}
              className="ml-4 text-xs font-medium underline cursor-pointer"
            >
              关闭
            </button>
          </div>
        )}
        <div className="flex-1 overflow-y-auto p-6">{children}</div>
      </main>
    </div>
  );
}
