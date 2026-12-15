import { invoke } from '@tauri-apps/api/core';
import { afterPreferences, queuePreference } from './preferenceBarrier';
import type { ProviderConfig } from './types';

export const modes = {
  text: ['纯文字翻译', '仅使用 OCR 文字，不发图；OCR 有错字时无法看图纠错 · 1 轮'],
  text_review: ['纯文字翻译＋校对', '纯文字初译后二次润色，全程不发图 · 2 轮'],
  vision: ['图文翻译', '结合带编号的局部预览图理解场景，速度最快 · 1 轮'],
  vision_review: ['图文翻译＋校对', '带图初译＋二轮校对，自动修正漏译、错字与称呼，实测最佳 · 2 轮'],
} as const;
export type TranslationMode = keyof typeof modes;
export type Capability = 'unknown' | 'text_only' | 'vision' | 'verified';
export function unavailable(p: ProviderConfig, mode = p.mode ?? 'text') {
  if (!mode.startsWith('vision')) return '';
  if (p.capability === 'text_only') return '当前模型仅支持文字';
  if (!['vision', 'verified'].includes(p.capability ?? 'unknown')) return '请在设置中测试看图能力或手动指定图文能力';
  return p.vlm_enabled ? '' : '未授权发送图片';
}

export function changeTranslation(p: ProviderConfig, patch: {mode?: TranslationMode; capability?: Capability},
  update: (providers: ProviderConfig[]) => void, command = 'translation_preference') {
  return queuePreference(async () => {
    const next = await invoke<ProviderConfig[]>(command, { providerId: p.provider_id, url: p.base_url, model: p.model, ...patch });
    update(next);
  });
}

export type Task = 'review' | 'retry' | 'fill' | 'local_ocr' | 'vision_ocr';
export interface Suggestion {
  id: string; page: number; before: string; after: string; version: string; ocr: boolean; manual: boolean;
}
export interface Report {
  warning?: string | null; changes: Suggestion[]; processed: number; failed: number; skipped: number; saved: number;
}
export function assist(input: {expected?: ProviderConfig; bookId: string; pageIds: string[]; regionId: string | null; providerId: string; templateId: string; task: Task}) {
  return afterPreferences(() => invoke<Report>('translation_assist', input));
}
export function applySuggestions(changes: Suggestion[]) {
  return invoke<number>('apply_suggestions', { changes });
}
