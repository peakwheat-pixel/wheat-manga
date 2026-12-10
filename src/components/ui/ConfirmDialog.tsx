import { useEffect, useId, useRef } from 'react';
import { Button } from './Button';

interface ConfirmDialogProps {
  open: boolean;
  title: string;
  description: string;
  confirmLabel?: string;
  cancelLabel?: string;
  destructive?: boolean;
  /** 暂时禁用确认按钮（例如等前置信息返回时再让用户决定）；取消始终可用 */
  confirmDisabled?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

/**
 * 原生 <dialog> 模态确认框（严格遵循 modern-web-guidance: dialog）
 * - 使用 showModal()，不重复添加 role="dialog" 或 aria-modal
 * - 破坏性操作默认将 autofocus 放在安全的取消按钮
 * - close 事件中读取并立即重置 dialog.returnValue = ''
 */
export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel = '确认',
  cancelLabel = '取消',
  destructive = false,
  confirmDisabled = false,
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const titleId = useId();

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && !dlg.open) {
      dlg.showModal();
      dlg.querySelector<HTMLButtonElement>(destructive ? '[value="cancel"]' : '[value="confirm"]')?.focus();
    } else if (!open && dlg.open) {
      dlg.close();
    }
  }, [open, destructive]);

  const handleClose = () => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    const val = dlg.returnValue;
    dlg.returnValue = '';
    if (val === 'confirm') {
      onConfirm();
    } else {
      onCancel();
    }
  };

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      onClose={handleClose}
      className="m-auto w-full max-w-md rounded-xl border border-[var(--border)] bg-[var(--surface)] p-6 text-[var(--ink)] shadow-xl"
    >
      <h1 id={titleId} className="text-base font-semibold text-[var(--ink)]">
        {title}
      </h1>
      <p className="mt-2 whitespace-pre-line text-sm leading-relaxed text-[var(--ink-secondary)]">{description}</p>
      <form method="dialog" className="mt-5 flex justify-end gap-2.5">
        <Button type="submit" value="cancel" variant="outline" autoFocus={destructive}>
          {cancelLabel}
        </Button>
        <Button
          type="submit"
          value="confirm"
          variant={destructive ? 'danger' : 'primary'}
          autoFocus={!destructive}
          disabled={confirmDisabled}
        >
          {confirmLabel}
        </Button>
      </form>
    </dialog>
  );
}
