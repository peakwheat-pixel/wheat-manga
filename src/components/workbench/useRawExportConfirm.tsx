import { useCallback, useRef, useState } from 'react';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';

/**
 * promise 版的「使用原图」确认。导出时该页没有可用的擦除底图，`rasterizePageToBytes` 会调用 confirmRaw 询问是否回退原图。
 * 用法：`const rawConfirm = useRawExportConfirm();` 把 `rawConfirm.confirmRaw` 传给导出函数，并在页面里渲染 `{rawConfirm.dialog}`。
 */
export function useRawExportConfirm() {
  const [pageNumber, setPageNumber] = useState<number | null>(null);
  const resolver = useRef<((ok: boolean) => void) | null>(null);

  const confirmRaw = useCallback((pageNo: number) => {
    // 上一次询问还没有结束就再次调用：先把上一次按「取消」了结，避免它的 Promise 永远挂起
    resolver.current?.(false);
    return new Promise<boolean>((resolve) => {
      resolver.current = resolve;
      setPageNumber(pageNo);
    });
  }, []);

  const settle = (ok: boolean) => {
    const resolve = resolver.current;
    resolver.current = null;
    setPageNumber(null);
    resolve?.(ok);
  };

  const dialog = (
    <ConfirmDialog
      open={pageNumber !== null}
      title="该页没有擦除底图"
      description={pageNumber !== null ? `第 ${pageNumber} 页没有可用的擦除底图，将使用原图导出，图上会保留原文。` : ''}
      confirmLabel="使用原图导出"
      destructive
      onCancel={() => settle(false)}
      onConfirm={() => settle(true)}
    />
  );

  return { confirmRaw, dialog };
}
