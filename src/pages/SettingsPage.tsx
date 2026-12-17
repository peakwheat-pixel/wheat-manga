import { changeTranslation } from '@/lib/translation';
import { isLoopbackUrl } from '@/components/settings/providerDraft';
import { useEffect, useRef, useState } from 'react';
import { BackupSection } from '@/components/settings/BackupSection';
import { GeneralSettings } from '@/components/settings/GeneralSettings';
import { ReaderPrefsCard } from '@/components/settings/ReaderPrefsCard';
import { FontsManageCard } from '@/components/settings/FontsManageCard';
import { ModelsSection } from '@/components/settings/ModelsSection';
import { PipelineDefaultsCard } from '@/components/settings/PipelineDefaultsCard';
import { PromptTemplatesSection } from '@/components/settings/PromptTemplatesSection';
import { ProvidersSection } from '@/components/settings/ProvidersSection';
import { TypesetDefaultsCard } from '@/components/settings/TypesetDefaultsCard';
import { useSettingsData } from '@/components/settings/useSettingsData';
import { WorkbenchPrefsCard } from '@/components/settings/WorkbenchPrefsCard';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { useActivity } from '@/lib/workbenchActivity';
import { api } from '@/lib/tauri';
import type { AppInfo } from '@/lib/types';
import { SettingsNav, sections, type Section } from '@/components/settings/SettingsNav';

const resources = {
  general: ['settings'], typeset: ['settings', 'fonts'], fonts: ['fonts', 'settings'], canvas: ['settings'],
  pipeline: ['settings'], models: ['settings', 'models'], translation: ['settings', 'providers'],
  templates: ['settings', 'templates'], backup: ['backups'],
} as const;

interface SettingsPageProps {
  appInfo: AppInfo | null;
  onRefreshAll: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function SettingsPage({ appInfo, onRefreshAll, onNotify }: SettingsPageProps) {
  const [tab, setTab] = useState<Section>('typeset');
  const data = useSettingsData(onRefreshAll, onNotify);

  const openDir = async (kind: 'models' | 'fonts' | 'backups' | 'logs') => {
    try {
      await api.openAppSubdir(kind);
    } catch (err) {
      onNotify('error', String(err));
    }
  };

  const activity = useActivity();
  const locked = (activity === 'pipeline' || activity === 'region' || activity === 'exporting')
    && (tab === 'translation' || tab === 'models' || tab === 'templates' || tab === 'pipeline' || tab === 'backup');
  const content = useRef<HTMLDivElement>(null);
  const { request, restoreEpoch } = data;
  useEffect(() => {
    for (const key of resources[tab]) request(key);
  }, [tab, request, restoreEpoch]);
  const ready = (section: Section) => resources[section].every((key) => data.status[key] === 'ready');
  const error = resources[tab].find((key) => data.status[key] === 'error');
  const select = (next: Section) => {
    setTab(next);
    requestAnimationFrame(() => {
      content.current?.focus({ preventScroll: true });
      content.current?.scrollIntoView?.({ block: 'nearest' });
    });
  };

  return (
    <div className="mx-auto max-w-[1440px] space-y-4" data-help-topic={sections[tab][2]}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-xl font-bold text-[var(--ink)]">设置</h1>
        <span role="status" className="text-xs text-[var(--ink-muted)]">
          {data.restoring ? '正在恢复备份…' : data.changing ? '正在处理…' : data.pending ? '正在保存偏好…' : data.failed.length
            ? '部分偏好保存失败，已恢复原值。请重新修改。' : '偏好自动保存，表单请点击保存或添加'}
        </span>
      </div>
      <div className="grid items-start gap-4 lg:grid-cols-[11rem_minmax(0,1fr)] xl:gap-6" inert={data.restoring || data.changing}>
        <SettingsNav current={tab} select={select} />
        <div className="min-w-0">
        {locked && <p role="status" className="mb-3 text-sm text-[var(--ink-secondary)]">任务运行中。为保持本次任务配置一致，完成后可修改此分类。</p>}
        {locked && tab === 'translation' && data.providers.filter(p => p.vlm_enabled).map(p =>
          <button className="mb-2 mr-2 rounded border px-2 py-1 text-xs" key={p.provider_id}
            onClick={() => void changeTranslation(p, {}, data.setProviders, 'revoke_images').then(
              () => onNotify('info', '已撤销发图授权，已发出的请求无法收回'), e => onNotify('error', String(e)))}>
            立即撤销发图 · {p.name}
          </button>)}
        <div inert={locked} ref={content} tabIndex={-1} aria-label={sections[tab][0]} className="min-w-0 outline-none [overflow-wrap:anywhere]">
          {!ready(tab) && (error
            ? <div role="alert" className="p-4 text-sm">无法加载{sections[tab][0]}。
                <button className="text-[var(--accent)] underline" onClick={() => data.request(error, true)}>重试</button>
              </div>
            : <p className="p-4 text-sm" role="status">正在加载{sections[tab][0]}…</p>)}
          {tab === 'general' && ready(tab) && (
            <div className="space-y-4">
              <GeneralSettings values={data.settingsMap} save={data.handleSetSetting} />
              <ReaderPrefsCard settingsMap={data.settingsMap} onSetSetting={data.handleSetSetting} />
            </div>
          )}
          {tab === 'typeset' && ready(tab) &&
            <TypesetDefaultsCard saveRevision={data.saveRevision} settingsMap={data.settingsMap} fonts={data.fonts} onSetSetting={data.handleSetSetting} />
          }
          {tab === 'canvas' && ready(tab) && <WorkbenchPrefsCard settingsMap={data.settingsMap} onSetSetting={data.handleSetSetting} />}
          {tab === 'fonts' && ready(tab) && <FontsManageCard settings={data.settingsMap} save={data.handleSetSetting} fontsDir={appInfo?.fonts_dir ?? ''} fonts={data.fonts} onOpenFontsDir={() => void openDir('fonts')}
            onRescanFonts={() => void data.change(data.reloadFonts)}
          />}
          {ready('models') && <div hidden={tab !== 'models'}>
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
                onSaveHttpSecret={async (mid, tok, task, endpoint, withoutKey) => data.change(async () => {
                  try {
                    await api.saveHttpPluginSecret(mid, tok, task, endpoint, withoutKey);
                    data.setModels((prev) => prev.map((m) => m.id === mid && m.task === task ? { ...m, has_secret: !!tok, authorized: true } : m));
                    onNotify('info', withoutKey ? `已允许插件 ${mid} 无密钥访问` : `已保存插件 ${mid} 的凭据到 Windows 凭据管理器`);
                    return true;
                  } catch (err) {
                    onNotify('error', String(err));
                    return false;
                  }
                })}
                onDeleteHttpSecret={async (mid, task) => data.change(async () => {
                  try {
                    await api.deleteHttpPluginSecret(mid, task);
                    data.setModels((prev) => prev.map((m) => m.id === mid && m.task === task ? { ...m, has_secret: false, authorized: isLoopbackUrl(String(m.defaults?.endpoint)) } : m));
                    onNotify('info', `已清除插件 ${mid} 的凭据与授权`);
                  } catch (err) {
                    onNotify('error', String(err));
                  }
                })}
                onRefresh={async () => data.change(async () => {
                  try {
                    data.setModels(await api.scanModels());
                    onNotify('info', '已完成 models/ 目录扫描');
                  } catch (err) {
                    onNotify('error', String(err));
                  }
                })}
                onOpenDir={() => void openDir('models')}
              />
          </div>}
          {tab === 'pipeline' && ready(tab) &&
            <PipelineDefaultsCard settingsMap={data.settingsMap} onSetSetting={data.handleSetSetting} saveRevision={data.saveRevision} />}
          {ready('translation') && <div hidden={tab !== 'translation'}>
              <ProvidersSection
                key={data.restoreEpoch}
                providers={data.providers} onProviders={data.setProviders}
                activeProviderId={String(data.settingsMap['translation.active_provider_id'] ?? 'ollama-local')}
                onSelectActiveProvider={(pid) => data.handleSetSetting('translation.active_provider_id', pid)}
                onSaveProvider={(input) => data.change(() => data.handleSaveProvider(input))}
                onDeleteProvider={(id) => data.change(() => data.handleDeleteProvider(id))}
                onDeleteSecret={(id) => data.change(() => data.handleDeleteSecret(id))}
                onNotify={onNotify}
              />
          </div>}
          {ready('templates') && <div hidden={tab !== 'templates'}>
              <PromptTemplatesSection
                pending={data.pending > 0}
                activeId={String(data.settingsMap['translation.active_template_id'] ?? '')}
                onSelect={(id) => void data.handleSetSetting('translation.active_template_id', id)}
                key={`templates-${data.restoreEpoch}`}
                templates={data.templates}
                onSaveTemplate={async (input) => data.change(async () => {
                  try {
                    const saved = await api.upsertPromptTemplate(input);
                    data.setTemplates((prev) => [...prev.filter((t) => t.id !== saved.id), saved]);
                    onNotify('info', `已保存模板「${input.name}」`);
                    return true;
                  } catch (err) {
                    onNotify('error', String(err));
                    return false;
                  }
                })}
                onDeleteTemplate={async (id) => data.change(async () => {
                  try {
                    await api.deletePromptTemplate(id);
                    data.setTemplates((prev) => prev.filter((t) => t.id !== id));
                    onNotify('info', '已删除自定义模板');
                  } catch (err) {
                    onNotify('error', String(err));
                  }
                })}
              />
          </div>}
          {tab === 'backup' && ready(tab) && (
            <BackupSection
              dataRoot={appInfo?.data_root ?? ''}
              isPortable={appInfo?.is_portable ?? false}
              backupsDir={appInfo?.backups_dir ?? ''}
              logsDir={appInfo?.logs_dir ?? ''}
              backups={data.backups}
              onCreateBackup={(cache) => data.change(() => data.handleCreateBackup(cache))}
              onRestoreBackup={data.handleRestoreBackup} restoreDisabled={data.pending > 0}
              onDeleteBackup={(file) => data.change(() => data.handleDeleteBackup(file))}
              onOpenBackupsDir={() => void openDir('backups')}
              onOpenLogsDir={() => void openDir('logs')}
              onCopyErrorLogs={data.handleCopyErrorLogs}
              onClearErrorLogs={data.handleClearErrorLogs}
            />
          )}

        </div>
        </div>
      </div>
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
