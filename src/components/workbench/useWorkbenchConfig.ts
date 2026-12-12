import { useCallback, useEffect, useState } from 'react';
import { ensureCustomFontLoaded } from '@/lib/fontLoader';
import { api } from '@/lib/tauri';
import { DEFAULT_TYPESET_POLICY, parseTypesetPolicy, type TypesetPolicy } from '@/lib/typesetPolicy';
import {
  DEFAULT_WORKBENCH_PREFS,
  isBasaltProvider,
  parseWorkbenchPrefs,
  resolveModeForProviderChange,
  type WorkbenchCompareMode,
} from '@/lib/workbenchPrefs';
import type { FontItem, PipelineMode, PromptTemplateItem, ProviderConfig, WorkbenchToolMode } from '@/lib/types';

function persistPref(key: string, val: unknown) {
  void api.setSettingValue(key, val).catch(() => undefined);
}

/** 工作台静态配置加载、Basalt 自动切错峰模式、设置联动与全局画布偏好记忆 */
export function useWorkbenchConfig(onNotify: (kind: 'info' | 'error', text: string) => void) {
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [settingsMap, setSettingsMap] = useState<Record<string, unknown>>({});
  const [savingTranslationQuality, setSavingTranslationQuality] = useState(false);
  const [typesetPolicy, setTypesetPolicy] = useState<TypesetPolicy>(DEFAULT_TYPESET_POLICY);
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
    Promise.all([api.listPromptTemplates(), api.listProviders(), api.getSettingsMap(), api.listFonts()])
      .then(([ts, ps, settings, fontList]) => {
        setTemplates(ts);
        setProviders(ps);
        setFonts(fontList);
        setSettingsMap(settings);
        setTypesetPolicy(parseTypesetPolicy(settings));
        const prefs = parseWorkbenchPrefs(settings);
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
        const matched = ps.find((p) => p.provider_id === activeId) ?? ps[0];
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
      setSettingsMap((prev) => {
        const nextMap = { ...prev, [key]: value };
        setTypesetPolicy(parseTypesetPolicy(nextMap));
        return nextMap;
      });
      void api.setSettingValue(key, value).catch((err) => onNotify('error', String(err)));
    },
    [onNotify],
  );

  const setHighQuality = async (enabled: boolean) => {
    setSavingTranslationQuality(true);
    try {
      await api.setSettingValue('translation.high_quality', enabled);
      setSettingsMap((prev) => ({ ...prev, 'translation.high_quality': enabled }));
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setSavingTranslationQuality(false);
    }
  };

  const handleTemplateChange = useCallback((nextId: string) => {
    setTemplateId(nextId);
    persistPref('translation.active_template_id', nextId);
  }, []);

  const handleProviderChange = useCallback(
    (nextId: string) => {
      setProviderId(nextId);
      persistPref('translation.active_provider_id', nextId);
      setPipelineMode((cur) => resolveModeForProviderChange(cur, nextId, providers));
    },
    [providers],
  );

  const setViewMode = useCallback((next: 'raw' | 'clean' | ((cur: 'raw' | 'clean') => 'raw' | 'clean')) => {
    setViewModeState((cur) => {
      const val = typeof next === 'function' ? next(cur) : next;
      persistPref('workbench.default_view_mode', val);
      return val;
    });
  }, []);

  const setCompareMode = useCallback((mode: WorkbenchCompareMode) => {
    setCompareModeState(mode);
    persistPref('workbench.default_compare_mode', mode);
  }, []);

  const toggleShowText = useCallback(() => {
    setShowTextState((cur) => {
      const next = !cur;
      persistPref('workbench.default_show_text', next);
      return next;
    });
  }, []);

  const toggleShowBoxes = useCallback(() => {
    setShowBoxesState((cur) => {
      const next = !cur;
      persistPref('workbench.default_show_boxes', next);
      return next;
    });
  }, []);

  const toggleShowIssues = useCallback(() => {
    setShowIssuesState((cur) => {
      const next = !cur;
      persistPref('workbench.default_show_issues', next);
      return next;
    });
  }, []);

  const setFontSizeOffset = useCallback((val: number) => {
    const next = Math.max(-20, Math.min(20, Math.round(val)));
    setTypesetPolicy((cur) => {
      if (next === cur.fontSizeOffset) return cur;
      return { ...cur, fontSizeOffset: next };
    });
    setSettingsMap((prev) => ({ ...prev, 'typeset.font_size_offset': next }));
    persistPref('typeset.font_size_offset', next);
  }, []);

  const stepFontSizeOffset = useCallback((delta: number) => {
    setTypesetPolicy((cur) => {
      const next = Math.max(-20, Math.min(20, Math.round(cur.fontSizeOffset + delta)));
      if (next === cur.fontSizeOffset) return cur;
      setSettingsMap((prev) => ({ ...prev, 'typeset.font_size_offset': next }));
      persistPref('typeset.font_size_offset', next);
      return { ...cur, fontSizeOffset: next };
    });
  }, []);

  const resetFontSizeOffset = useCallback(() => setFontSizeOffset(0), [setFontSizeOffset]);

  const setBoxPaddingPx = useCallback((val: number) => {
    const next = Math.max(-40, Math.min(80, Math.round(val)));
    setTypesetPolicy((cur) => {
      if (next === cur.boxPaddingPx) return cur;
      return { ...cur, boxPaddingPx: next };
    });
    setSettingsMap((prev) => ({ ...prev, 'typeset.box_padding_px': next }));
    persistPref('typeset.box_padding_px', next);
  }, []);

  const resetBoxPaddingPx = useCallback(() => setBoxPaddingPx(0), [setBoxPaddingPx]);

  return {
    fonts, settingsMap, typesetPolicy, templates, providers, templateId, providerId, pipelineMode,
    pageRangeText, brushRadiusNorm, toolMode, viewMode, compareMode, showText, showBoxes, showIssues,
    setTemplateId: handleTemplateChange, handleProviderChange, setPipelineMode, setPageRangeText, setBrushRadiusNorm,
    setToolMode, setViewMode, setCompareMode, toggleShowText, toggleShowBoxes, toggleShowIssues,
    updateSetting, setHighQuality, savingTranslationQuality, setFontSizeOffset, stepFontSizeOffset, resetFontSizeOffset,
    setBoxPaddingPx, resetBoxPaddingPx,
  };
}
