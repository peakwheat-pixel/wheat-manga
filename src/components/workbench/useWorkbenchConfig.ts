import { changeTranslation, unavailable, type TranslationMode } from '@/lib/translation';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { readPreferences, savePreference } from '@/components/settings/settingWrites';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { api } from '@/lib/tauri';
import { parseTypesetPolicy } from '@/lib/typesetPolicy';
import {
  DEFAULT_WORKBENCH_PREFS,
  isBasaltProvider,
  parseWorkbenchPrefs,
  recommendedTemplateForProvider,
  resolveModeForProviderChange,
  type WorkbenchCompareMode,
} from '@/lib/workbenchPrefs';
import type { FontItem, LanguageHint, PipelineMode, PromptTemplateItem, ProviderConfig, WorkbenchToolMode } from '@/lib/types';

/** 工作台静态配置加载、Basalt 自动切错峰模式、设置联动与全局画布偏好记忆 */
export function useWorkbenchConfig(onNotify: (kind: 'info' | 'error', text: string) => void) {
  const persistPref = useCallback((key: string, val: unknown) => {
    void savePreference(key, val).catch((err) => onNotify('error', `偏好仅本次有效，保存失败（${key}） ${String(err)}`));
  }, [onNotify]);
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [settingsMap, setSettingsMap] = useState<Record<string, unknown>>({});
  const [savingMode, setSavingMode] = useState(false);
  const typesetPolicy = useMemo(() => parseTypesetPolicy(settingsMap), [settingsMap]);
  const offset = useRef(0);
  const canvas = useRef({ ...DEFAULT_WORKBENCH_PREFS });
  const [templates, setTemplates] = useState<PromptTemplateItem[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [templateId, setTemplateId] = useState('');
  const [providerId, setProviderId] = useState('');
  const [pipelineMode, setPipelineMode] = useState<PipelineMode>('full');
  const [pageRangeText, setPageRangeText] = useState('');
  const [brushRadiusNorm, setBrushRadiusNorm] = useState(0.025);
  const [toolMode, setToolMode] = useState<WorkbenchToolMode>('select');
  const [viewMode, setViewModeState] = useState<'raw' | 'clean'>(DEFAULT_WORKBENCH_PREFS.viewMode);
  const [compareMode, setCompareModeState] = useState<WorkbenchCompareMode>(DEFAULT_WORKBENCH_PREFS.compareMode);
  const [showText, setShowTextState] = useState(DEFAULT_WORKBENCH_PREFS.showText);
  const [showBoxes, setShowBoxesState] = useState(DEFAULT_WORKBENCH_PREFS.showBoxes);
  const [showIssues, setShowIssuesState] = useState(DEFAULT_WORKBENCH_PREFS.showIssues);

  useEffect(() => {
    Promise.all([api.listPromptTemplates(), api.listProviders(), readPreferences(), api.listFonts().catch((err) => {
      onNotify('error', `字体列表加载失败，使用系统回退字体。${String(err)}`);
      return [] as FontItem[];
    })])
      .then(([ts, ps, settings, fontList]) => {
        setTemplates(ts);
        setProviders(ps);
        setFonts(fontList);
        setSettingsMap(settings);
        offset.current = parseTypesetPolicy(settings).fontSizeOffset;
        const prefs = parseWorkbenchPrefs(settings);
        canvas.current = prefs;
        setViewModeState(prefs.viewMode);
        setCompareModeState(prefs.compareMode);
        setShowTextState(prefs.showText);
        setShowBoxesState(prefs.showBoxes);
        setShowIssuesState(prefs.showIssues);
        fontList.filter((f) => f.source === 'custom').slice(0, 12).forEach((f) => {
          void ensureCustomFontLoaded(f).catch(() => undefined);
        });
        const savedTplId = String(settings['translation.active_template_id'] ?? '');
        const matchedTpl = ts.find((t) => t.id === savedTplId) ?? ts[0];
        if (matchedTpl) setTemplateId(matchedTpl.id);
        const activeId = String(settings['translation.active_provider_id'] ?? '');
        const matched = ps.find((p) => p.provider_id === (activeId || 'ollama-local'));
        if (!matched) onNotify('error', '默认供应商不可用，请在翻译设置中重新选择。');
        if (matched) {
          setProviderId(matched.provider_id);
          if (isBasaltProvider(matched.provider_id, ps)) {
            setPipelineMode('staggered');
          }
        }
      })
      .catch((err) => onNotify('error', String(err)));
  }, [onNotify]);

  const updateSetting = useCallback(
    (key: string, value: unknown) => {
      if (key === 'typeset.font_size_offset') offset.current = Number(value);
      setSettingsMap((prev) => ({ ...prev, [key]: value }));
      persistPref(key, value);
    },
    [persistPref],
  );

  const setTranslationMode = async (mode: TranslationMode) => {
    const p = providers.find(item => item.provider_id === providerId);
    if (!p) return;
    setSavingMode(true);
    try {
      await changeTranslation(p, { mode }, setProviders);
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setSavingMode(false);
    }
  };

  const testVision = async () => {
    const p = providers.find(item => item.provider_id === providerId);
    if (!p || savingMode) return;
    setSavingMode(true);
    try {
      await changeTranslation(p, {}, setProviders, 'test_vision');
      onNotify('info', '看图验证通过，可以在翻译方式中选择图文翻译。');
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setSavingMode(false);
    }
  };

  const select = async (key: string, next: string, apply: () => void) => {
    setSavingMode(true);
    try { await savePreference(key, next); apply(); }
    catch (e) { onNotify('error', String(e)); }
    finally { setSavingMode(false); }
  };
  const handleTemplateChange = (id: string) => select('translation.active_template_id', id, () => setTemplateId(id));
  const handleProviderChange = (id: string) => select('translation.active_provider_id', id, () => {
    setProviderId(id);
    setPipelineMode(cur => resolveModeForProviderChange(cur, id, providers));
  });

  const applyBasaltPlanPreset = async (id: string, languageHint?: LanguageHint, templateOverride?: string) => {
    setSavingMode(true);
    try {
      if (providerId !== id) {
        await savePreference('translation.active_provider_id', id);
        setProviderId(id);
      }
      setPipelineMode(cur => resolveModeForProviderChange(cur, id, providers));
      const recTpl = templateOverride ?? recommendedTemplateForProvider(id, languageHint);
      if (recTpl && templates.some((t) => t.id === recTpl) && templateId !== recTpl) {
        await savePreference('translation.active_template_id', recTpl);
        setTemplateId(recTpl);
      }
      const target = providers.find((item) => item.provider_id === id);
      if (target && target.mode !== 'vision_review' && !unavailable(target, 'vision_review')) {
        await changeTranslation(target, { mode: 'vision_review' }, setProviders);
      }
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setSavingMode(false);
    }
  };

  const setViewMode = useCallback((next: 'raw' | 'clean' | ((cur: 'raw' | 'clean') => 'raw' | 'clean')) => {
    const val = typeof next === 'function' ? next(canvas.current.viewMode) : next;
    canvas.current.viewMode = val;
    setViewModeState(val);
    persistPref('workbench.default_view_mode', val);
  }, [persistPref]);

  const setCompareMode = useCallback((mode: WorkbenchCompareMode) => {
    setCompareModeState(mode);
    persistPref('workbench.default_compare_mode', mode);
  }, [persistPref]);


  const toggleShowText = useCallback(() => {
    const next = !canvas.current.showText;
    canvas.current.showText = next;
    setShowTextState(next);
    persistPref('workbench.default_show_text', next);
  }, [persistPref]);

  const toggleShowBoxes = useCallback(() => {
    const next = !canvas.current.showBoxes;
    canvas.current.showBoxes = next;
    setShowBoxesState(next);
    persistPref('workbench.default_show_boxes', next);
  }, [persistPref]);

  const toggleShowIssues = useCallback(() => {
    const next = !canvas.current.showIssues;
    canvas.current.showIssues = next;
    setShowIssuesState(next);
    persistPref('workbench.default_show_issues', next);
  }, [persistPref]);

  const setFontSizeOffset = useCallback((val: number) => {
    const next = Math.max(-20, Math.min(20, Math.round(val)));
    if (next !== offset.current) updateSetting('typeset.font_size_offset', next);
  }, [updateSetting]);

  const stepFontSizeOffset = useCallback((delta: number) => {
    setFontSizeOffset(offset.current + delta);
  }, [setFontSizeOffset]);

  const resetFontSizeOffset = useCallback(() => setFontSizeOffset(0), [setFontSizeOffset]);

  const setBoxPaddingPx = useCallback((val: number) => {
    updateSetting('typeset.box_padding_px', Math.max(-40, Math.min(80, Math.round(val))));
  }, [updateSetting]);

  const resetBoxPaddingPx = useCallback(() => setBoxPaddingPx(0), [setBoxPaddingPx]);

  return {
    fonts, settingsMap, typesetPolicy, templates, providers, templateId, providerId, pipelineMode,
    pageRangeText, brushRadiusNorm, toolMode, viewMode, compareMode, showText, showBoxes, showIssues,
    setTemplateId: handleTemplateChange, handleProviderChange, applyBasaltPlanPreset, setPipelineMode, setPageRangeText, setBrushRadiusNorm,
    setToolMode, setViewMode, setCompareMode, toggleShowText, toggleShowBoxes, toggleShowIssues,
    updateSetting, setTranslationMode, testVision, savingMode, setFontSizeOffset, stepFontSizeOffset, resetFontSizeOffset,
    setBoxPaddingPx, resetBoxPaddingPx,
  };
}
