import type { ReadingStateItem } from './types';

export type ReaderDefaultDirection = ReadingStateItem['read_direction'];

export interface ReaderPrefs {
  defaultDirection: ReaderDefaultDirection;
  mouseClickTurn: boolean;
  mouseWheelTurn: boolean;
}

export const DEFAULT_READER_PREFS: ReaderPrefs = {
  defaultDirection: 'ltr',
  mouseClickTurn: true,
  mouseWheelTurn: true,
};

export function parseReaderPrefs(settingsMap?: Record<string, unknown> | null): ReaderPrefs {
  const rawDir = settingsMap?.['reader.default_direction'];
  const defaultDirection: ReaderDefaultDirection =
    rawDir === 'rtl' || rawDir === 'ltr' || rawDir === 'webtoon'
      ? rawDir
      : DEFAULT_READER_PREFS.defaultDirection;
  const rawClick = settingsMap?.['reader.mouse_click_turn'];
  const rawWheel = settingsMap?.['reader.mouse_wheel_turn'];
  return {
    defaultDirection,
    mouseClickTurn: typeof rawClick === 'boolean' ? rawClick : DEFAULT_READER_PREFS.mouseClickTurn,
    mouseWheelTurn: typeof rawWheel === 'boolean' ? rawWheel : DEFAULT_READER_PREFS.mouseWheelTurn,
  };
}

/** 从条漫切回单/双页时回落到用户默认的非条漫翻页方向（默认左翻） */
export function nonWebtoonDefaultDirection(defaultDirection: ReaderDefaultDirection): 'ltr' | 'rtl' {
  return defaultDirection === 'rtl' ? 'rtl' : 'ltr';
}

/** 根据点击水平比例（0~1）计算翻页方向：左 35% / 右 35% 触发翻页，中间 30% 为安全区 */
export function resolveClickTurnDelta(ratioX: number, rtl: boolean): -1 | 0 | 1 {
  if (!Number.isFinite(ratioX)) return 0;
  if (ratioX <= 0.35) return rtl ? 1 : -1;
  if (ratioX >= 0.65) return rtl ? -1 : 1;
  return 0;
}

export type ReaderKeyAction =
  | { type: 'escape' }
  | { type: 'toggle_immersive' }
  | { type: 'toggle_bookmark' }
  | { type: 'toggle_nav' }
  | { type: 'step'; delta: -1 | 1 }
  | { type: 'jump_edge'; edge: 'start' | 'end' };

export interface KeyEventLike {
  key: string;
  ctrlKey?: boolean;
  altKey?: boolean;
  metaKey?: boolean;
  shiftKey?: boolean;
}

/** 阅读器全局快捷键解析（输入框与弹窗过滤由调用方负责） */
export function resolveReaderKeyAction(
  ev: KeyEventLike,
  layoutMode: ReadingStateItem['layout_mode'],
  rtl: boolean,
): ReaderKeyAction | null {
  if (ev.ctrlKey || ev.altKey || ev.metaKey) return null;
  if (ev.key === 'Escape') return { type: 'escape' };
  if (ev.shiftKey) {
    if (ev.key === ' ' && layoutMode !== 'strip') return { type: 'step', delta: -1 };
    return null;
  }
  const lower = ev.key.toLowerCase();
  if (lower === 'f') return { type: 'toggle_immersive' };
  if (lower === 'b') return { type: 'toggle_bookmark' };
  if (lower === 't') return { type: 'toggle_nav' };
  if (ev.key === '[') return { type: 'step', delta: -1 };
  if (ev.key === ']') return { type: 'step', delta: 1 };
  if (layoutMode === 'strip') return null;
  if (ev.key === 'ArrowLeft' || lower === 'a') return { type: 'step', delta: rtl ? 1 : -1 };
  if (ev.key === 'ArrowRight' || lower === 'd') return { type: 'step', delta: rtl ? -1 : 1 };
  if (ev.key === 'PageDown' || ev.key === ' ' || lower === 's') return { type: 'step', delta: 1 };
  if (ev.key === 'PageUp' || lower === 'w') return { type: 'step', delta: -1 };
  if (ev.key === 'Home') return { type: 'jump_edge', edge: 'start' };
  if (ev.key === 'End') return { type: 'jump_edge', edge: 'end' };
  return null;
}
