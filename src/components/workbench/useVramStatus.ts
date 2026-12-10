import { useCallback, useEffect, useState } from 'react';
import { api } from '@/lib/tauri';
import type { VramResidencyStatus } from '@/lib/types';

/** 显存驻留状态：进入工作台时查一次，之后每 15 秒轮询；轮询失败静默 */
export function useVramStatus() {
  const [vramStatus, setVramStatus] = useState<VramResidencyStatus | null>(null);

  const refreshVramStatus = useCallback(async () => {
    try { setVramStatus(await api.getVramStatus()); } catch { /* 忽略轮询错误 */ }
  }, []);

  useEffect(() => {
    void refreshVramStatus();
    const id = window.setInterval(() => { void refreshVramStatus(); }, 15000);
    return () => window.clearInterval(id);
  }, [refreshVramStatus]);

  return { vramStatus, refreshVramStatus };
}
