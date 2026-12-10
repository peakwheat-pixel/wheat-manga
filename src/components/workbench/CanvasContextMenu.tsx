import { useEffect, useId, useImperativeHandle, useRef, useState, forwardRef } from 'react';
import {
  Eraser,
  FolderSearch,
  Languages,
  Lock,
  MapPin,
  Merge,
  Trash2,
  WrapText,
} from 'lucide-react';
import type { RegionItem } from '@/lib/types';

export interface ContextMenuPayload {
  clientX: number;
  clientY: number;
  normX: number;
  normY: number;
  region: RegionItem | null;
}

export interface CanvasContextMenuHandle {
  openAt: (payload: ContextMenuPayload) => void;
}

interface CanvasContextMenuProps {
  payload: ContextMenuPayload | null;
  selectedCount: number;
  /** 多选里含加锁框：合并按钮禁用。本组件拿不到气泡列表，由父组件判断后传入 */
  selectionHasLock?: boolean;
  pageLocked: boolean;
  onClose: () => void;
  onRevealSource: () => void;
  onPinIssueHere: (nx: number, ny: number, regionId?: string) => void;
  onMergeSelected: () => void;
  onReInpaint: (regionId: string) => void;
  onRetranslate: (regionId: string) => void;
  onSmartBreak: (regionId: string) => void;
  onToggleLock: (region: RegionItem, field: 'translation_locked' | 'inpaint_locked') => void;
  onDeleteRegion: (regionId: string) => void;
}

const HAS_NATIVE_POPOVER =
  typeof HTMLElement !== 'undefined' && Object.hasOwn(HTMLElement.prototype, 'popover');

export const CanvasContextMenu = forwardRef<CanvasContextMenuHandle, CanvasContextMenuProps>(
  function CanvasContextMenu(props, ref) {
    const {
      payload,
      selectedCount,
      selectionHasLock = false,
      pageLocked,
      onClose,
      onRevealSource,
      onPinIssueHere,
      onMergeSelected,
      onReInpaint,
      onRetranslate,
      onSmartBreak,
      onToggleLock,
      onDeleteRegion,
    } = props;
    const menuId = useId();
    const anchorRef = useRef<HTMLSpanElement>(null);
    const popoverRef = useRef<HTMLDivElement>(null);
    const [fallbackOpen, setFallbackOpen] = useState(false);

    useEffect(() => {
      const el = popoverRef.current;
      if (!el || !HAS_NATIVE_POPOVER) return;
      const onToggle = (ev: Event) => {
        const tev = ev as ToggleEvent;
        if (tev.newState === 'closed') onClose();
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
          const left = Math.min(next.clientX, Math.max(8, window.innerWidth - 220));
          const top = Math.min(next.clientY, Math.max(8, window.innerHeight - 280));
          pop.style.left = `${left}px`;
          pop.style.top = `${top}px`;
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

    const region = payload?.region ?? null;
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
          <div role="menu" aria-label="画布快捷操作" className="space-y-0.5">
            <button type="button" role="menuitem" className={btnCls} onClick={() => act(onRevealSource)}>
              <FolderSearch className="h-3.5 w-3.5" />
              打开原图所在文件夹
            </button>
            {payload && (
              <button
                type="button"
                role="menuitem"
                className={btnCls}
                onClick={() => act(() => onPinIssueHere(payload.normX, payload.normY, region?.id))}
              >
                <MapPin className="h-3.5 w-3.5" />
                在此处钉选问题
              </button>
            )}
            {selectedCount >= 2 && (
              <button
                type="button"
                role="menuitem"
                disabled={pageLocked || selectionHasLock}
                className={btnCls}
                onClick={() => act(onMergeSelected)}
              >
                <Merge className="h-3.5 w-3.5" />
                合并所选气泡（{selectedCount} 个）
              </button>
            )}
            {region && (
              <>
                <div className="my-1 border-t border-[var(--border)]" />
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked || region.inpaint_locked}
                  className={btnCls}
                  onClick={() => act(() => onReInpaint(region.id))}
                >
                  <Eraser className="h-3.5 w-3.5" />
                  强制 LaMa 重擦
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked || region.translation_locked}
                  className={btnCls}
                  onClick={() => act(() => onRetranslate(region.id))}
                >
                  <Languages className="h-3.5 w-3.5" />
                  单框重译
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked}
                  className={btnCls}
                  onClick={() => act(() => onSmartBreak(region.id))}
                >
                  <WrapText className="h-3.5 w-3.5" />
                  智能避头尾断行
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked}
                  className={btnCls}
                  onClick={() => act(() => onToggleLock(region, 'translation_locked'))}
                >
                  <Lock className="h-3.5 w-3.5" />
                  {region.translation_locked ? '解除译文锁' : '锁定译文'}
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked}
                  className={btnCls}
                  onClick={() => act(() => onToggleLock(region, 'inpaint_locked'))}
                >
                  <Lock className="h-3.5 w-3.5" />
                  {region.inpaint_locked ? '解除擦除锁' : '锁定擦除'}
                </button>
                <button
                  type="button"
                  role="menuitem"
                  disabled={pageLocked || region.translation_locked || region.inpaint_locked || region.region_locked}
                  className={`${btnCls} text-[var(--danger)]`}
                  onClick={() => act(() => onDeleteRegion(region.id))}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                  删除气泡
                </button>
              </>
            )}
          </div>
        </div>
      </>
    );
  },
);
