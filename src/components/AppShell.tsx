import { useEffect, useRef, useState, type ReactNode } from 'react';
import { BookOpen, Library, PanelLeftClose, PanelLeftOpen, Settings, Sparkles, X } from 'lucide-react';
import type { AppInfo, NavTab } from '@/lib/types';
import { cn } from '@/lib/utils';
import { HelpCenter } from './HelpCenter';

export interface ToastItem {
  id: number;
  kind: 'info' | 'error';
  text: string;
}

interface AppShellProps {
  activeTab: NavTab;
  onTabChange: (tab: NavTab) => void;
  appInfo: AppInfo | null;
  toast: ToastItem | null;
  onDismissToast: () => void;
  children: ReactNode;
}

const SIDEBAR_STORAGE_KEY = 'nm.sidebar.collapsed';
const TOAST_INFO_MS = 3500;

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
  const [collapsed, setCollapsed] = useState<boolean>(() => {
    try {
      return typeof window !== 'undefined' && window.localStorage.getItem(SIDEBAR_STORAGE_KEY) === '1';
    } catch {
      return false;
    }
  });
  const [toastHovered, setToastHovered] = useState(false);
  const remainingRef = useRef(TOAST_INFO_MS);
  const startedAtRef = useRef(0);
  const onDismissRef = useRef(onDismissToast);
  onDismissRef.current = onDismissToast;

  const toggleSidebar = () => {
    setCollapsed((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem(SIDEBAR_STORAGE_KEY, next ? '1' : '0');
      } catch {
        // 忽略受限存储异常
      }
      return next;
    });
  };

  useEffect(() => {
    remainingRef.current = TOAST_INFO_MS;
    setToastHovered(false);
  }, [toast?.id]);

  useEffect(() => {
    if (!toast || toast.kind !== 'info' || toastHovered) return;
    const wait = Math.max(0, remainingRef.current);
    startedAtRef.current = Date.now();
    const timer = window.setTimeout(() => {
      onDismissRef.current();
    }, wait);
    return () => {
      window.clearTimeout(timer);
      const elapsed = Date.now() - startedAtRef.current;
      remainingRef.current = Math.max(0, remainingRef.current - elapsed);
    };
  }, [toast?.id, toast?.kind, toastHovered]);

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-[var(--bg)] text-[var(--ink)]">
      <aside
        className={cn(
          'flex shrink-0 flex-col border-r border-[var(--border)] bg-[var(--surface)] py-4 transition-[width] duration-150',
          collapsed ? 'w-14 px-2' : 'w-56 px-2.5',
        )}
      >
        <div className={cn('mb-5 flex items-start', collapsed ? 'flex-col items-center gap-2' : 'justify-between gap-1 px-1')}>
          {collapsed ? (
            <img
              src="/app-icon.png"
              alt="wheat-translator"
              title="wheat-translator"
              className="h-7 w-7 shrink-0 rounded-lg shadow-xs"
            />
          ) : (
            <div className="flex min-w-0 items-center gap-2">
              <img
                src="/app-icon.png"
                alt="wheat-translator"
                className="h-7 w-7 shrink-0 rounded-lg shadow-xs"
              />
              <div className="min-w-0">
                <div className="whitespace-nowrap text-[13px] font-bold tracking-tight text-[var(--ink)]">wheat-translator</div>
                <div
                  className="mt-0.5 truncate text-[11px] text-[var(--ink-muted)]"
                  title={appInfo?.vram_budget_note}
                >
                  {appInfo?.cuda_status_message ??
                    (appInfo?.cuda_enabled ? 'GPU CUDA 已启用' : '纯 CPU 底座模式')}
                </div>
              </div>
            </div>
          )}
          <button
            type="button"
            onClick={toggleSidebar}
            title={collapsed ? '展开侧边栏' : '折叠侧边栏'}
            aria-label={collapsed ? '展开侧边栏' : '折叠侧边栏'}
            className="rounded-md p-1.5 text-[var(--ink-muted)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)] cursor-pointer"
          >
            {collapsed ? <PanelLeftOpen className="h-4 w-4" /> : <PanelLeftClose className="h-4 w-4" />}
          </button>
        </div>

        <nav className="flex flex-1 flex-col gap-1">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                title={collapsed ? item.label : undefined}
                aria-label={item.label}
                onClick={() => onTabChange(item.id)}
                className={cn(
                  'flex items-center rounded-lg py-2 text-sm font-medium transition-colors cursor-pointer',
                  collapsed ? 'justify-center px-0' : 'gap-2.5 px-3',
                  active
                    ? 'bg-[var(--accent-soft)] text-[var(--accent)]'
                    : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)]',
                )}
              >
                <Icon className="h-4 w-4 shrink-0" />
                {!collapsed && <span>{item.label}</span>}
              </button>
            );
          })}
        </nav>

        <div className={cn('mt-auto border-t border-[var(--border)] pt-3 text-xs text-[var(--ink-muted)]', collapsed ? 'text-center' : 'px-2')}>
          <HelpCenter activeTab={activeTab} collapsed={collapsed} />
          <div>{collapsed ? `v${appInfo?.version ?? '0.1'}` : `版本 v${appInfo?.version ?? '0.1.0'}`}</div>
          {!collapsed && (
            <div className="mt-0.5 truncate" title={appInfo?.data_root}>
              {appInfo?.is_portable ? '便携模式' : '标准数据目录'}
            </div>
          )}
        </div>
      </aside>

      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        <div
          className={cn(
            'min-h-0 flex-1',
            activeTab === 'workbench' || activeTab === 'reader'
              ? 'flex flex-col overflow-hidden p-2.5'
              : 'overflow-y-auto p-6',
          )}
        >
          {children}
        </div>
      </main>

      {toast && (
        <div
          role={toast.kind === 'error' ? 'alert' : 'status'}
          onMouseEnter={() => setToastHovered(true)}
          onMouseLeave={() => setToastHovered(false)}
          className={cn(
            'fixed right-5 bottom-5 z-50 flex max-w-md items-start gap-3 rounded-xl border px-4 py-3 text-sm shadow-lg backdrop-blur-xs',
            toast.kind === 'error'
              ? 'border-red-300 bg-[var(--danger-soft)] text-[var(--danger)]'
              : 'border-emerald-300 bg-[var(--success-soft)] text-[var(--success)]',
          )}
        >
          <span className="flex-1 break-words leading-snug">{toast.text}</span>
          <button
            type="button"
            onClick={onDismissToast}
            aria-label="关闭提示"
            className="mt-0.5 shrink-0 rounded p-0.5 opacity-80 hover:opacity-100 cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      )}
    </div>
  );
}
