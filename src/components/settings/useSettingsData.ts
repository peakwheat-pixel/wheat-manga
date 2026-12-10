import { useCallback, useEffect, useState } from 'react';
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

  const loadSettingsData = useCallback(async () => {
    try {
      const [m, f, p, b, t, s] = await Promise.all([
        api.scanModels(),
        api.listFonts(),
        api.listProviders(),
        api.listBackups(),
        api.listPromptTemplates(),
        api.getSettingsMap(),
      ]);
      setModels(m);
      setFonts(f);
      setProviders(p);
      setBackups(b);
      setTemplates(t);
      setSettingsMap(s);
    } catch (err) {
      onNotify('error', String(err));
    }
  }, [onNotify]);

  useEffect(() => {
    void loadSettingsData();
  }, [loadSettingsData]);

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
      setBackups(await api.listBackups());
      onNotify('info', `整库备份成功：${entry.filename}`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleRestoreBackup = async (filename: string, trusted: string | null = null) => {
    try {
      const res = await api.restoreBackup(filename, trusted);
      setProviders([]);
      setRestoreEpoch((v) => v + 1);
      await onRefreshAll();
      await loadSettingsData();
      onNotify(
        res.warning ? 'error' : 'info',
        `${res.warning || '整库恢复完成。'} 请核对供应商端点。仅本机已授权的相同端点和看图权限可继续使用，其他请重新输入凭据并保存。`,
      );
    } catch (err) {
      const message = String(err);
      const request = parseRestoreTrust(message);
      if (request) setTrust({ filename, ...request });
      else onNotify('error', message);
    }
  };

  const handleDeleteBackup = async (filename: string) => {
    try {
      await api.deleteBackup(filename);
      setBackups(await api.listBackups());
      onNotify('info', `已删除备份 ${filename}`);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const handleSetSetting = async (key: string, value: unknown) => {
    try {
      await api.setSettingValue(key, value);
      setSettingsMap((prev) => ({ ...prev, [key]: value }));
      onNotify('info', `已更新设置项 ${key}`);
    } catch (err) {
      onNotify('error', String(err));
    }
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
    restoreEpoch, trust, setTrust, models, setModels, fonts, reloadFonts, providers, backups, templates, setTemplates, settingsMap,
    handleSaveProvider, handleDeleteProvider, handleDeleteSecret, handleCreateBackup, handleRestoreBackup,
    handleDeleteBackup, handleSetSetting, handleCopyErrorLogs, handleClearErrorLogs,
  };
}
