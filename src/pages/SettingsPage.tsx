import { useCallback, useEffect, useState } from 'react';
import { BackupSection } from '@/components/settings/BackupSection';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { GeneralSection } from '@/components/settings/GeneralSection';
import { ModelsSection } from '@/components/settings/ModelsSection';
import { PromptTemplatesSection } from '@/components/settings/PromptTemplatesSection';
import { ProvidersSection } from '@/components/settings/ProvidersSection';
import { parseRestoreTrust } from '@/lib/restoreTrust';
import { api } from '@/lib/tauri';
import type {
  AppInfo,
  BackupEntry,
  FontItem,
  ModelPluginInfo,
  PromptTemplateItem,
  ProviderConfig,
  SaveProviderInput,
} from '@/lib/types';

interface SettingsPageProps {
  appInfo: AppInfo | null;
  onRefreshAll: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function SettingsPage({ appInfo, onRefreshAll, onNotify }: SettingsPageProps) {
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
      const next = await api.saveProvider(input);
      setProviders(next);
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
      onNotify(res.warning ? 'error' : 'info', `${res.warning || '整库恢复完成。'} 请核对供应商端点。仅本机已授权的相同端点和看图权限可继续使用，其他请重新输入凭据并保存。`);
    } catch (err) {
      const message = String(err);
      const request = parseRestoreTrust(message);
      if (request) {
        setTrust({ filename, ...request });
      } else onNotify('error', message);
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

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-xl font-bold text-[var(--ink)]">设置</h1>
        <p className="mt-1 text-sm text-[var(--ink-muted)]">
          外置模型插件扫描、Windows 凭据管理、整库备份恢复与流水线默认配置。
        </p>
      </div>

      <ModelsSection key={`models-${restoreEpoch}`}
        modelsDir={appInfo?.models_dir ?? ''}
        vramBudgetNote={appInfo?.vram_budget_note}
        cudaStatusMessage={appInfo?.cuda_status_message}
        models={models}
        activeModels={{
          detector: String(settingsMap['model.active.detector'] ?? ''),
          ocr: String(settingsMap['model.active.ocr'] ?? ''),
          inpaint: String(settingsMap['model.active.inpaint'] ?? ''),
          upscale: String(settingsMap['model.active.upscale'] ?? ''),
        }}
        onSelectActiveModel={(task, id) => void handleSetSetting(`model.active.${task}`, id)}
        onSaveHttpSecret={async (mid, tok, task) => {
          try {
            await api.saveHttpPluginSecret(mid, tok, task);
            setModels(await api.scanModels());
            onNotify('info', `已保存插件 ${mid} 的凭据到 Windows 凭据管理器`);
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
        onDeleteHttpSecret={async (mid, task) => {
          try {
            await api.deleteHttpPluginSecret(mid, task);
            setModels(await api.scanModels());
            onNotify('info', `已清除插件 ${mid} 的凭据`);
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
        onRefresh={async () => {
          try {
            setModels(await api.scanModels());
            onNotify('info', '已完成 models/ 目录扫描');
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
        onOpenDir={async () => {
          try {
            await api.openAppSubdir('models');
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
      />

      <ProvidersSection key={restoreEpoch}
        providers={providers}
        activeProviderId={String(settingsMap['translation.active_provider_id'] ?? 'ollama-local')}
        onSelectActiveProvider={(pid) => handleSetSetting('translation.active_provider_id', pid)}
        onSaveProvider={handleSaveProvider}
        onDeleteProvider={handleDeleteProvider}
        onDeleteSecret={handleDeleteSecret}
        onNotify={onNotify}
      />

      <ConfirmDialog
        open={trust !== null}
        title="信任备份引用的文件来源并恢复？"
        description={`仅在信任备份 ${trust?.filename ?? ''} 时继续。未知来源可能引用本机敏感文件，访问网络路径还可能向远端暴露身份信息。请核对以下来源。\n\n${trust?.preview ?? ''}`}
        destructive
        confirmLabel="信任这些来源并恢复"
        onCancel={() => setTrust(null)}
        onConfirm={() => {
          setTrust(null);
          if (trust) void handleRestoreBackup(trust.filename, trust.digest);
        }}
      />

      <BackupSection
        dataRoot={appInfo?.data_root ?? ''}
        isPortable={appInfo?.is_portable ?? false}
        backupsDir={appInfo?.backups_dir ?? ''}
        logsDir={appInfo?.logs_dir ?? ''}
        backups={backups}
        onCreateBackup={handleCreateBackup}
        onRestoreBackup={handleRestoreBackup}
        onDeleteBackup={handleDeleteBackup}
        onOpenBackupsDir={async () => {
          try { await api.openAppSubdir('backups'); } catch (err) { onNotify('error', String(err)); }
        }}
        onOpenLogsDir={async () => {
          try { await api.openAppSubdir('logs'); } catch (err) { onNotify('error', String(err)); }
        }}
        onCopyErrorLogs={handleCopyErrorLogs}
        onClearErrorLogs={handleClearErrorLogs}
      />

      <GeneralSection
        settingsMap={settingsMap}
        fontsDir={appInfo?.fonts_dir ?? ''}
        fonts={fonts}
        onSetSetting={handleSetSetting}
        onOpenFontsDir={async () => {
          try {
            await api.openAppSubdir('fonts');
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
      />

      <PromptTemplatesSection key={`templates-${restoreEpoch}`}
        templates={templates}
        onSaveTemplate={async (input) => {
          try {
            await api.upsertPromptTemplate(input);
            setTemplates(await api.listPromptTemplates());
            onNotify('info', `已保存模板「${input.name}」`);
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
        onDeleteTemplate={async (id) => {
          try {
            await api.deletePromptTemplate(id);
            setTemplates(await api.listPromptTemplates());
            onNotify('info', '已删除自定义模板');
          } catch (err) {
            onNotify('error', String(err));
          }
        }}
      />
    </div>
  );
}
