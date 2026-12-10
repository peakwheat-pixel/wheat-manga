import { useState } from 'react';
import { BackupSection } from '@/components/settings/BackupSection';
import { FontsManageCard } from '@/components/settings/FontsManageCard';
import { ModelsSection } from '@/components/settings/ModelsSection';
import { PipelineDefaultsCard } from '@/components/settings/PipelineDefaultsCard';
import { PromptTemplatesSection } from '@/components/settings/PromptTemplatesSection';
import { ProvidersSection } from '@/components/settings/ProvidersSection';
import { TypesetDefaultsCard } from '@/components/settings/TypesetDefaultsCard';
import { useSettingsData } from '@/components/settings/useSettingsData';
import { WorkbenchPrefsCard } from '@/components/settings/WorkbenchPrefsCard';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { api } from '@/lib/tauri';
import type { AppInfo } from '@/lib/types';
import { cn } from '@/lib/utils';

type SettingsTab = 'typeset' | 'pipeline' | 'translation' | 'backup';

const SETTINGS_TABS: { id: SettingsTab; label: string }[] = [
  { id: 'typeset', label: '排版与画布' },
  { id: 'pipeline', label: '模型与流水线' },
  { id: 'translation', label: '翻译与模板' },
  { id: 'backup', label: '备份与日志' },
];

interface SettingsPageProps {
  appInfo: AppInfo | null;
  onRefreshAll: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function SettingsPage({ appInfo, onRefreshAll, onNotify }: SettingsPageProps) {
  const [tab, setTab] = useState<SettingsTab>('typeset');
  const data = useSettingsData(onRefreshAll, onNotify);

  const openDir = async (kind: 'models' | 'fonts' | 'backups' | 'logs') => {
    try {
      await api.openAppSubdir(kind);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-[var(--ink)]">设置</h1>
          <p className="mt-1 text-sm text-[var(--ink-muted)]">
            自动字体与画布偏好、外置模型扫描、翻译供应商及整库备份恢复。
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-1 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-1">
          {SETTINGS_TABS.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => setTab(item.id)}
              className={cn(
                'rounded-lg px-3 py-1.5 text-xs font-medium whitespace-nowrap transition-colors cursor-pointer',
                tab === item.id
                  ? 'bg-[var(--accent)] text-white shadow-xs'
                  : 'text-[var(--ink-secondary)] hover:bg-[var(--surface-muted)] hover:text-[var(--ink)]',
              )}
            >
              {item.label}
            </button>
          ))}
        </div>
      </div>

      {tab === 'typeset' && (
        <div className="space-y-4">
          <TypesetDefaultsCard settingsMap={data.settingsMap} fonts={data.fonts} onSetSetting={data.handleSetSetting} />
          <WorkbenchPrefsCard settingsMap={data.settingsMap} onSetSetting={data.handleSetSetting} />
          <FontsManageCard fontsDir={appInfo?.fonts_dir ?? ''} fonts={data.fonts} onOpenFontsDir={() => void openDir('fonts')}
            onRescanFonts={() => void data.reloadFonts()}
          />
        </div>
      )}

      {tab === 'pipeline' && (
        <div className="space-y-4">
          <ModelsSection
            key={`models-${data.restoreEpoch}`}
            modelsDir={appInfo?.models_dir ?? ''}
            vramBudgetNote={appInfo?.vram_budget_note}
            cudaStatusMessage={appInfo?.cuda_status_message}
            models={data.models}
            activeModels={{
              detector: String(data.settingsMap['model.active.detector'] ?? ''),
              ocr: String(data.settingsMap['model.active.ocr'] ?? ''),
              inpaint: String(data.settingsMap['model.active.inpaint'] ?? ''),
              upscale: String(data.settingsMap['model.active.upscale'] ?? ''),
            }}
            onSelectActiveModel={(task, id) => void data.handleSetSetting(`model.active.${task}`, id)}
            onSaveHttpSecret={async (mid, tok, task) => {
              try {
                await api.saveHttpPluginSecret(mid, tok, task);
                data.setModels(await api.scanModels());
                return true;
                onNotify('info', `已保存插件 ${mid} 的凭据到 Windows 凭据管理器`);
              } catch (err) {
                onNotify('error', String(err));
                return false;
              }
            }}
            onDeleteHttpSecret={async (mid, task) => {
              try {
                await api.deleteHttpPluginSecret(mid, task);
                data.setModels(await api.scanModels());
                onNotify('info', `已清除插件 ${mid} 的凭据`);
              } catch (err) {
                onNotify('error', String(err));
              }
            }}
            onRefresh={async () => {
              try {
                data.setModels(await api.scanModels());
                onNotify('info', '已完成 models/ 目录扫描');
              } catch (err) {
                onNotify('error', String(err));
              }
            }}
            onOpenDir={() => void openDir('models')}
          />
          <PipelineDefaultsCard settingsMap={data.settingsMap} onSetSetting={data.handleSetSetting} />
        </div>
      )}

      {tab === 'translation' && (
        <div className="space-y-4">
          <ProvidersSection
            key={data.restoreEpoch}
            providers={data.providers}
            activeProviderId={String(data.settingsMap['translation.active_provider_id'] ?? 'ollama-local')}
            onSelectActiveProvider={(pid) => data.handleSetSetting('translation.active_provider_id', pid)}
            onSaveProvider={data.handleSaveProvider}
            onDeleteProvider={data.handleDeleteProvider}
            onDeleteSecret={data.handleDeleteSecret}
            onNotify={onNotify}
          />
          <PromptTemplatesSection
            key={`templates-${data.restoreEpoch}`}
            templates={data.templates}
            onSaveTemplate={async (input) => {
              try {
                await api.upsertPromptTemplate(input);
                data.setTemplates(await api.listPromptTemplates());
                return true;
                onNotify('info', `已保存模板「${input.name}」`);
              } catch (err) {
                onNotify('error', String(err));
                return false;
              }
            }}
            onDeleteTemplate={async (id) => {
              try {
                await api.deletePromptTemplate(id);
                data.setTemplates(await api.listPromptTemplates());
                onNotify('info', '已删除自定义模板');
              } catch (err) {
                onNotify('error', String(err));
              }
            }}
          />
        </div>
      )}

      {tab === 'backup' && (
        <BackupSection
          dataRoot={appInfo?.data_root ?? ''}
          isPortable={appInfo?.is_portable ?? false}
          backupsDir={appInfo?.backups_dir ?? ''}
          logsDir={appInfo?.logs_dir ?? ''}
          backups={data.backups}
          onCreateBackup={data.handleCreateBackup}
          onRestoreBackup={data.handleRestoreBackup}
          onDeleteBackup={data.handleDeleteBackup}
          onOpenBackupsDir={() => void openDir('backups')}
          onOpenLogsDir={() => void openDir('logs')}
          onCopyErrorLogs={data.handleCopyErrorLogs}
          onClearErrorLogs={data.handleClearErrorLogs}
        />
      )}

      <ConfirmDialog
        open={data.trust !== null}
        title="信任备份引用的文件来源并恢复？"
        description={`仅在信任备份 ${data.trust?.filename ?? ''} 时继续。未知来源可能引用本机敏感文件，访问网络路径还可能向远端暴露身份信息。请核对以下来源。\n\n${data.trust?.preview ?? ''}`}
        destructive
        confirmLabel="信任这些来源并恢复"
        onCancel={() => data.setTrust(null)}
        onConfirm={() => {
          const cur = data.trust;
          data.setTrust(null);
          if (cur) void data.handleRestoreBackup(cur.filename, cur.digest);
        }}
      />
    </div>
  );
}
