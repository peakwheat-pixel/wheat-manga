import { forwardRef, useEffect, useId, useImperativeHandle, useRef, useState } from 'react';
import {
  Eraser,
  FolderSearch,
  ImageDown,
  Languages,
  Lock,
  Play,
  ScanText,
  Sparkles,
  SquareDashed,
  Type,
  Unlock,
} from 'lucide-react';
import type { PageItem, PipelineMode } from '@/lib/types';

export interface PageContextMenuPayload {
  clientX: number;
  clientY: number;
  page: PageItem;
}

export interface PageListContextMenuHandle {
  openAt: (payload: PageContextMenuPayload) => void;
}

interface PageListContextMenuProps {
  payload: PageContextMenuPayload | null;
  running: boolean;
  onClose: () => void;
  onRunPageMode: (page: PageItem, mode: PipelineMode) => void;
  onTogglePageLock: (page: PageItem) => void;
  onExportPagePng: (page: PageItem) => void;
  onRevealPageSource: (pageId: string) => void;
}

const HAS_NATIVE_POPOVER =
  typeof HTMLElement !== 'undefined' && Object.hasOwn(HTMLElement.prototype, 'popover');

export const PageListContextMenu = forwardRef<PageListContextMenuHandle, PageListContextMenuProps>(
  function PageListContextMenu(props, ref) {
    const {
      payload, running, onClose, onRunPageMode, onTogglePageLock, onExportPagePng, onRevealPageSource,
    } = props;
    const menuId = useId();
    const anchorRef = useRef<HTMLSpanElement>(null);
    const popoverRef = useRef<HTMLDivElement>(null);
    const [fallbackOpen, setFallbackOpen] = useState(false);

    useEffect(() => {
      const el = popoverRef.current;
      if (!el || !HAS_NATIVE_POPOVER) return;
      const onToggle = (ev: Event) => {
        if ((ev as ToggleEvent).newState === 'closed') onClose();
      };
      el.addEventListener('toggle', onToggle);
      return () => el.removeEventListener('toggle', onToggle);
    }, [onClose]);

    useEffect(() => {
      if (HAS_NATIVE_POPOVER || !fallbackOpen) return;
      const onDown = (e: PointerEvent) => {
        if (!popoverRef.current?.contains(e.target as Node)) {
          setFallbackOpen(false);
          onClose();
        }
      };
      window.addEventListener('pointerdown', onDown);
      return () => window.removeEventListener('pointerdown', onDown);
    }, [fallbackOpen, onClose]);

    useImperativeHandle(ref, () => ({
      openAt(next) {
        const pop = popoverRef.current as (HTMLDivElement & { showPopover?: (o?: { source?: Element }) => void }) | null;
        const anchor = anchorRef.current;
        if (!pop || !anchor) return;
        const supportsAnchor = HAS_NATIVE_POPOVER && typeof CSS !== 'undefined' && CSS.supports('anchor-name: --a');
        if (supportsAnchor) {
          anchor.style.left = `${next.clientX}px`;
          anchor.style.top = `${next.clientY}px`;
          pop.showPopover?.({ source: anchor });
        } else {
          pop.style.left = `${Math.min(next.clientX, Math.max(8, window.innerWidth - 220))}px`;
          pop.style.top = `${Math.min(next.clientY, Math.max(8, window.innerHeight - 360))}px`;
          if (HAS_NATIVE_POPOVER) pop.showPopover?.();
          else setFallbackOpen(true);
        }
        const firstBtn = pop.querySelector('button:not(:disabled)') as HTMLButtonElement | null;
        firstBtn?.focus();
      },
    }));

    const act = (fn: () => void) => {
      const pop = popoverRef.current as (HTMLDivElement & { hidePopover?: () => void }) | null;
      if (HAS_NATIVE_POPOVER) pop?.hidePopover?.();
      else setFallbackOpen(false);
      fn();
    };

    const page = payload?.page ?? null;
    const lockedOrBusy = !page || page.page_locked || running;
    const btnCls =
      'flex w-full items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs hover:bg-[var(--surface-muted)] disabled:opacity-40 cursor-pointer';

    return (
      <>
        <span ref={anchorRef} className="menu-anchor" aria-hidden="true" />
        <div
          ref={popoverRef}
          id={menuId}
          {...(HAS_NATIVE_POPOVER ? { popover: 'auto' } : {})}
          className={`nm-context-menu ${!HAS_NATIVE_POPOVER && fallbackOpen ? 'fixed z-50 block' : !HAS_NATIVE_POPOVER ? 'hidden' : ''}`}
        >
          {page && (
            <div role="menu" aria-label="单页快捷操作" className="space-y-0.5">
              <div className="px-2.5 py-1 text-[11px] font-semibold text-[var(--ink-muted)]">
                第 {page.page_index + 1} 页单页操作
              </div>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'full'))}>
                <Play className="h-3.5 w-3.5" />
                单页完整翻译
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'staggered'))}>
                <Sparkles className="h-3.5 w-3.5" />
                单页错峰运行 (16GB 省显存)
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'detect'))}>
                <SquareDashed className="h-3.5 w-3.5" />
                仅检测本页气泡
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'ocr_translate'))}>
                <ScanText className="h-3.5 w-3.5" />
                按现有框 OCR + 翻译
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'translate'))}>
                <Languages className="h-3.5 w-3.5" />
                仅重译本页
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'inpaint'))}>
                <Eraser className="h-3.5 w-3.5" />
                仅重新消字 (LaMa)
              </button>
              <button type="button" role="menuitem" disabled={lockedOrBusy} className={btnCls} onClick={() => act(() => onRunPageMode(page, 'retypeset'))}>
                <Type className="h-3.5 w-3.5" />
                重新排版渲染本页
              </button>
              <div className="my-1 border-t border-[var(--border)]" />
              <button type="button" role="menuitem" disabled={running} className={btnCls} onClick={() => act(() => onTogglePageLock(page))}>
                {page.page_locked ? <Unlock className="h-3.5 w-3.5" /> : <Lock className="h-3.5 w-3.5" />}
                {page.page_locked ? '解锁此页' : '锁定此页'}
              </button>
              <button type="button" role="menuitem" disabled={running} className={btnCls} onClick={() => act(() => onExportPagePng(page))}>
                <ImageDown className="h-3.5 w-3.5" />
                导出此页 PNG
              </button>
              <button type="button" role="menuitem" className={btnCls} onClick={() => act(() => onRevealPageSource(page.id))}>
                <FolderSearch className="h-3.5 w-3.5" />
                打开原图所在文件夹
              </button>
            </div>
          )}
        </div>
      </>
    );
  },
);
