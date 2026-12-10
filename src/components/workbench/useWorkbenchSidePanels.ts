import { useState } from 'react';

function readBoolStorage(key: string): boolean {
  try {
    return typeof window !== 'undefined' && window.localStorage.getItem(key) === '1';
  } catch {
    return false;
  }
}

function writeBoolStorage(key: string, val: boolean) {
  try {
    window.localStorage.setItem(key, val ? '1' : '0');
  } catch {
    // 忽略受限存储异常
  }
}

export function useWorkbenchSidePanels() {
  const [leftCollapsed, setLeftCollapsed] = useState(() => readBoolStorage('nm.wb.leftCollapsed'));
  const [rightCollapsed, setRightCollapsed] = useState(() => readBoolStorage('nm.wb.rightCollapsed'));

  const toggleLeft = () =>
    setLeftCollapsed((v) => {
      const next = !v;
      writeBoolStorage('nm.wb.leftCollapsed', next);
      return next;
    });

  const toggleRight = () =>
    setRightCollapsed((v) => {
      const next = !v;
      writeBoolStorage('nm.wb.rightCollapsed', next);
      return next;
    });

  return { leftCollapsed, rightCollapsed, setRightCollapsed, toggleLeft, toggleRight };
}
