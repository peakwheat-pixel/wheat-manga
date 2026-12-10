import { useEffect, useRef } from 'react';
import type { WorkbenchToolMode } from '@/lib/types';

interface UseWorkbenchShortcutsOptions {
  enabled: boolean;
  pageLocked: boolean;
  blocked: boolean;
  onStepPage: (delta: -1 | 1) => void;
  onStepRegion: (delta: -1 | 1, crossPageOnEnd?: boolean) => Promise<void>;
  onFlushInspector: () => Promise<void>;
  onFocusTranslation?: () => void;
  onNudgeSelected?: (dx: number, dy: number) => void;
  onToolModeChange: (mode: WorkbenchToolMode) => void;
  onToggleViewMode: () => void;
}

export function useWorkbenchShortcuts({
  enabled,
  pageLocked,
  blocked,
  onStepPage,
  onStepRegion,
  onFlushInspector,
  onFocusTranslation,
  onNudgeSelected,
  onToolModeChange,
  onToggleViewMode,
}: UseWorkbenchShortcutsOptions) {
  const handlerRef = useRef<(ev: KeyboardEvent) => void>(() => {});

  handlerRef.current = (ev: KeyboardEvent) => {
    if (!enabled || ev.defaultPrevented || ev.isComposing || document.querySelector('dialog[open]')) return;
    const el = ev.target as HTMLElement | null;
    const inInput = !!el?.closest('input, textarea, select, [contenteditable], [popover]');

    // Ctrl+Enter：允许在译文 textarea 内直接保存并跳转下一个气泡（末框跳下一页第 1 框），并自动聚焦新译文框
    if ((ev.ctrlKey || ev.metaKey) && ev.key === 'Enter') {
      ev.preventDefault();
      void (async () => {
        await onFlushInspector();
        await onStepRegion(1, true);
        onFocusTranslation?.();
      })();
      return;
    }

    // Alt+ArrowUp / Alt+ArrowDown：在任何聚焦状态快速切气泡并居中聚焦
    if (ev.altKey && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      void onStepRegion(ev.key === 'ArrowUp' ? -1 : 1, false);
      return;
    }

    if (inInput || ev.ctrlKey || ev.metaKey || ev.altKey) return;

    if (!pageLocked && !blocked && onNudgeSelected && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown' || ev.key === 'ArrowLeft' || ev.key === 'ArrowRight')) {
      ev.preventDefault();
      const step = ev.shiftKey ? 0.01 : 0.002;
      const dx = ev.key === 'ArrowLeft' ? -step : ev.key === 'ArrowRight' ? step : 0;
      const dy = ev.key === 'ArrowUp' ? -step : ev.key === 'ArrowDown' ? step : 0;
      onNudgeSelected(dx, dy);
      return;
    }

    if (ev.key === 'PageUp' || ev.key === '[') {
      ev.preventDefault();
      onStepPage(-1);
    } else if (ev.key === 'PageDown' || ev.key === ']') {
      ev.preventDefault();
      onStepPage(1);
    } else if (ev.key === 'Tab') {
      ev.preventDefault();
      void onStepRegion(ev.shiftKey ? -1 : 1, false);
    } else if (!ev.shiftKey) {
      const k = ev.key.toLowerCase();
      if (k === 'v') {
        ev.preventDefault();
        onToolModeChange('select');
      } else if (k === 'd' && !pageLocked && !blocked) {
        ev.preventDefault();
        onToolModeChange('draw');
      } else if (k === 'r' && !pageLocked && !blocked) {
        ev.preventDefault();
        onToolModeChange('restore_brush');
      } else if (k === 'e' && !pageLocked && !blocked) {
        ev.preventDefault();
        onToolModeChange('inpaint_brush');
      } else if (k === 'i') {
        ev.preventDefault();
        onToolModeChange('issue');
      } else if (k === 'h') {
        ev.preventDefault();
        onToggleViewMode();
      }
    }
  };

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => handlerRef.current(ev);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
}
