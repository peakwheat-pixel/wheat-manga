import { useCallback, useEffect, useRef, useState } from 'react';
import { readPreferences, savePreference } from './settingWrites';
import { parseRestoreTrust } from '@/lib/restoreTrust';
import { api } from '@/lib/tauri';
import type {
  BackupEntry,
  FontItem,
  ModelPluginInfo,
  PromptTemplateItem,
  ProviderConfig,
  SaveProviderInput,
} from '@/lib/types';

export function useSettingsData(
  onRefreshAll: () => Promise<void>,
  onNotify: (kind: 'info' | 'error', text: string) => void,
) {
  const [restoreEpoch, setRestoreEpoch] = useState(0);
  const [trust, setTrust] = useState<{ filename: string; digest: string; preview: string } | null>(null);
  const [models, setModels] = useState<ModelPluginInfo[]>([]);
  const [fonts, setFonts] = useState<FontItem[]>([]);
  const [providers, setProviders] = useState<ProviderConfig[]>([]);
  const [backups, setBackups] = useState<BackupEntry[]>([]);
  const [templates, setTemplates] = useState<PromptTemplateItem[]>([]);
  const [settingsMap, setSettingsMap] = useState<Record<string, unknown>>({});

  const [saveRevision, setSaveRevision] = useState(0);
  const [pending, setPending] = useState(0);
  const [failed, setFailed] = useState<string[]>([]);
  const [changing, setChanging] = useState(false);
  const change = async <T,>(action: () => Promise<T>) => {
    setChanging(true);
    try { return await action(); } finally { setChanging(false); }
  };
  const [restoring, setRestoring] = useState(false);
  type Resource = 'settings' | 'fonts' | 'models' | 'providers' | 'templates' | 'backups';
  const [status, setStatus] = useState<Partial<Record<Resource, 'loading' | 'ready' | 'error'>>>({});
  const started = useRef(new Set<Resource>());
  const generation = useRef(0);
  const request = useCallback((key: Resource, retry = false) => {
    if (started.current.has(key) && !retry) return;
    started.current.add(key);
    const epoch = generation.current;
    setStatus((prev) => ({ ...prev, [key]: 'loading' }));
    const load = async <T,>(fetch: () => Promise<T>, apply: (value: T) => void) => {
      try {
        const result = await fetch();
        if (epoch !== generation.current) return;
        apply(result);
        setStatus((prev) => ({ ...prev, [key]: 'ready' }));
      } catch (err) {
        if (epoch !== generation.current) return;
        setStatus((prev) => ({ ...prev, [key]: 'error' }));
        onNotify('error', String(err));
      }
    };
    switch (key) {
      case 'settings': return void load(readPreferences, setSettingsMap);
      case 'fonts': return void load(api.listFonts, setFonts);
      case 'models': return void load(api.scanModels, setModels);
      case 'providers': return void load(api.listProviders, setProviders);
      case 'templates': return void load(api.listPromptTemplates, setTemplates);
      case 'backups': return void load(api.listBackups, setBackups);
    }
  }, [onNotify]);

  useEffect(() => { request('settings'); }, [request, restoreEpoch]);

  const handleSaveProvider = async (input: SaveProviderInput): Promise<boolean> => {
    try {
      setProviders(await api.saveProvider(input));
      onNotify('info', `已保存供应商「${input.name}」`);
      return true;
    } catch (err) {
      onNotify('error', String(err));
      return false;
    }
  };

  const handleDeleteProvider = async (providerId: string) => {
    try {
      setProviders(await api.deleteProvider(providerId));
      onNotify('info', `已删除供应商 ${providerId}`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleDeleteSecret = async (providerId: string) => {
    try {
      await api.deleteProviderSecret(providerId);
      setProviders(await api.listProviders());
      onNotify('info', '已从系统凭据管理器清除该 API Key');
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleCreateBackup = async (includeCache: boolean) => {
    try {
      const entry = await api.createBackup(includeCache);
      setBackups((prev) => [entry, ...prev.filter((b) => b.filename !== entry.filename)]);
      onNotify('info', `整库备份成功：${entry.filename}`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleRestoreBackup = async (filename: string, trusted: string | null = null) => {
    if (pending || restoring) return;
    setRestoring(true);
    try {
      const res = await api.restoreBackup(filename, trusted);
      generation.current++;
      started.current.clear();
      setStatus({});
      setFailed([]);
      setSettingsMap({});
      setProviders([]);
      setRestoreEpoch((v) => v + 1);
      await onRefreshAll();

      onNotify(
        res.warning ? 'error' : 'info',
        `${res.warning || '整库恢复完成。'} 请核对供应商端点。仅本机已授权的相同端点和看图权限可继续使用，其他请重新输入凭据并保存。`,
      );
    } catch (err) {
      const message = String(err);
      const request = parseRestoreTrust(message);
      if (request) setTrust({ filename, ...request });
      else onNotify('error', message);
    } finally { setRestoring(false); }
  };

  const handleDeleteBackup = async (filename: string) => {
    try {
      await api.deleteBackup(filename);
      setBackups((prev) => prev.filter((b) => b.filename !== filename));
      onNotify('info', `已删除备份 ${filename}`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const last = useRef(new Map<string, { value: unknown; done: Promise<void> }>());
  const confirmed = useRef<Record<string, unknown>>({});
  const handleSetSetting = async (key: string, value: unknown) => {
    if (restoring || status.settings !== 'ready') return;
    const prior = last.current.get(key);
    if (prior && prior.value === value) return prior.done;
    if (!prior) confirmed.current[key] = settingsMap[key];
    setPending((n) => n + 1);
    setSettingsMap((prev) => ({ ...prev, [key]: value }));
    const done = savePreference(key, value).then(() => {
      confirmed.current[key] = value;
      setFailed((prev) => prev.filter((item) => item !== key));
    }).catch((err) => {
      if (last.current.get(key)?.done !== done) return;
      const saved = confirmed.current[key];
      setSettingsMap((prev) => ({ ...prev, [key]: saved }));
      setFailed((prev) => [...new Set([...prev, key])]);
      setSaveRevision((v) => v + 1);
      onNotify('error', `设置保存失败，已恢复上次的值（${key}） ${String(err)}`);
    }).finally(() => {
      if (last.current.get(key)?.done === done) last.current.delete(key);
      setPending((n) => n - 1);
    });
    last.current.set(key, { value, done });
    return done;
  };

  const handleCopyErrorLogs = async () => {
    try {
      const text = await api.getRecentErrorLogs(50);
      if (!text.trim()) { onNotify('info', '当前暂无错误日志记录'); return; }
      await navigator.clipboard.writeText(text);
      onNotify('info', `已复制最近 ${text.trim().split('\n').length} 条错误日志（errors.jsonl）到剪贴板`);
    } catch (err) {
      onNotify('error', `复制日志失败，请直接打开日志目录读取 errors.jsonl: ${String(err)}`);
    }
  };

  const handleClearErrorLogs = async () => {
    try {
      await api.clearErrorLogs();
      onNotify('info', '已清空错误日志');
    } catch (err) { onNotify('error', String(err)); }
  };

  /** 重新扫描字体：向外置 fonts/ 放入 .ttf/.otf 后不必重进设置页 */
  const reloadFonts = useCallback(async () => {
    try {
      setFonts(await api.listFonts());
      onNotify('info', '已重新扫描字体');
    } catch (err) { onNotify('error', String(err)); }
  }, [onNotify]);

  return {
    change, changing, status, request, saveRevision, pending, failed, restoring,
    restoreEpoch, trust, setTrust, models, setModels, fonts, reloadFonts, providers, setProviders, backups, templates, setTemplates, settingsMap,
    handleSaveProvider, handleDeleteProvider, handleDeleteSecret, handleCreateBackup, handleRestoreBackup,
    handleDeleteBackup, handleSetSetting, handleCopyErrorLogs, handleClearErrorLogs,
  };
}
