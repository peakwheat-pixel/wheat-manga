import type { LanguageHint, PipelineMode, ProviderConfig } from './types.ts';

export type WorkbenchCompareMode = 'single' | 'side_by_side' | 'top_bottom';

export interface WorkbenchCanvasPrefs {
  viewMode: 'clean' | 'raw';
  compareMode: WorkbenchCompareMode;
  showText: boolean;
  showBoxes: boolean;
  showIssues: boolean;
}

export const DEFAULT_WORKBENCH_PREFS: WorkbenchCanvasPrefs = {
  viewMode: 'clean',
  compareMode: 'single',
  showText: true,
  showBoxes: true,
  showIssues: true,
};

function readBool(raw: unknown, fallback: boolean): boolean {
  return typeof raw === 'boolean' ? raw : fallback;
}

export function parseWorkbenchPrefs(settings?: Record<string, unknown> | null): WorkbenchCanvasPrefs {
  if (!settings) return { ...DEFAULT_WORKBENCH_PREFS };
  const rawView = settings['workbench.default_view_mode'];
  const viewMode = rawView === 'raw' || rawView === 'clean' ? rawView : DEFAULT_WORKBENCH_PREFS.viewMode;
  const rawCmp = settings['workbench.default_compare_mode'];
  const compareMode: WorkbenchCompareMode =
    rawCmp === 'single' || rawCmp === 'side_by_side' || rawCmp === 'top_bottom'
      ? rawCmp
      : DEFAULT_WORKBENCH_PREFS.compareMode;
  return {
    viewMode,
    compareMode,
    showText: readBool(settings['workbench.default_show_text'], DEFAULT_WORKBENCH_PREFS.showText),
    showBoxes: readBool(settings['workbench.default_show_boxes'], DEFAULT_WORKBENCH_PREFS.showBoxes),
    showIssues: readBool(settings['workbench.default_show_issues'], DEFAULT_WORKBENCH_PREFS.showIssues),
  };
}

export function isBasaltProvider(
  providerId: string,
  providers: Pick<ProviderConfig, 'provider_id' | 'name'>[],
): boolean {
  if (providerId === 'basalt-qwen4' || providerId.toLowerCase().startsWith('basalt')) return true;
  const matched = providers.find((p) => p.provider_id === providerId);
  return Boolean(matched && matched.name.toLowerCase().includes('basalt'));
}

/** 切换翻译供应商时：若选中 Basalt 本地大模型，默认自动切至错峰一键翻；其他保持用户当前模式 */
export function resolveModeForProviderChange(
  currentMode: PipelineMode,
  nextProviderId: string,
  providers: Pick<ProviderConfig, 'provider_id' | 'name'>[],
): PipelineMode {
  if (isBasaltProvider(nextProviderId, providers)) {
    return 'staggered';
  }
  return currentMode;
}

/** Basalt 推荐方案对应的默认提示词模板（区分韩漫与英文条漫） */
export function recommendedTemplateForProvider(providerId: string, languageHint?: LanguageHint): string | null {
  if (providerId === 'basalt-plan3-gemma4-26b') return 'builtin-ja-casual';
  if (providerId === 'basalt-plan1b-qwen4-heretic') {
    return languageHint === 'en' ? 'builtin-en-webtoon' : 'builtin-ko-webtoon';
  }
  return null;
}
