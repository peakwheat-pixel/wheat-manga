import { ProviderVision } from './ProviderVision';
import { isLoopbackUrl } from './providerDraft';
import { useState } from 'react';
import { Check, KeyRound, ListFilter, Plus, Save, Trash2, Wifi } from 'lucide-react';
import { groups, providerGroup } from './providerPresets';
import { ProviderAddForm } from '@/components/settings/ProviderAddForm';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input, Select } from '@/components/ui/Input';
import { hasUnsavedProviderChanges, useProviderDrafts } from '@/components/settings/providerDraft';
import { api } from '@/lib/tauri';
import type { ProviderConfig, SaveProviderInput } from '@/lib/types';

interface ProvidersSectionProps {
  providers: ProviderConfig[];
  onProviders?: (next: ProviderConfig[]) => void;
  activeProviderId: string;
  onSelectActiveProvider: (providerId: string) => Promise<void>;
  onSaveProvider: (input: SaveProviderInput) => Promise<boolean>;
  onDeleteProvider: (providerId: string) => Promise<void>;
  onDeleteSecret: (providerId: string) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

/** 开启「允许发送漫画预览图」的实际行为，供手动开启前知情 */
const VLM_SEND_NOTE =
  '仅图文方式会发送带编号的 JPEG 预览图，长边最多 1024px。图文校对两轮均发图，分段和重试可能增加费用。云端默认关闭，文字方式全程不发图。';
const THINKING_NOTE = '默认推荐勾选：跳过思考链可提速 5–8 倍；仅疑难日漫单页精翻时可取消勾选（后端不支持时自动降级）。';

export function ProvidersSection({
  providers, onProviders,
  activeProviderId,
  onSelectActiveProvider,
  onSaveProvider,
  onDeleteProvider,
  onDeleteSecret,
  onNotify,
}: ProvidersSectionProps) {
  const [group, setGroup] = useState('');
  const drafts = useProviderDrafts(providers.map((p) => p.provider_id));
  const {
    draftKeys, draftUrls, draftModels, draftVlms, draftDisableThinkings, draftLaunchCommands,
    fetchedModels, probeStatus, busyProbePids, busyModelsPids, clearDraft,
    updateUrl, updateModel, updateKey, updateVlm, updateThinking, updateLaunch,
    beginProbe, finishProbe, beginModelFetch, finishModelFetch, failModelFetch,
  } = drafts;
  const [deletingPid, setDeletingPid] = useState<string | null>(null);
  const [clearingSecretPid, setClearingSecretPid] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  const hasUnsavedChanges = (p: ProviderConfig) => hasUnsavedProviderChanges(p, {
    url: draftUrls[p.provider_id], model: draftModels[p.provider_id], key: draftKeys[p.provider_id],
    vlm: draftVlms[p.provider_id], thinking: draftDisableThinkings[p.provider_id], launch: draftLaunchCommands[p.provider_id],
  });

  const handleTest = async (p: ProviderConfig) => {
    if (hasUnsavedChanges(p)) { onNotify('info', '此供应商有未保存修改，请先点击「保存」后再测试连接'); return; }
    const epoch = beginProbe(p.provider_id);
    try {
      const msg = await api.testProviderConnection(p.provider_id);
      if (finishProbe(p.provider_id, epoch, { ok: true, text: msg })) onNotify('info', `${p.name}：${msg}`);
    } catch (err) { const text = String(err); if (finishProbe(p.provider_id, epoch, { ok: false, text })) onNotify('error', text); }
  };

  const handleFetchModels = async (p: ProviderConfig) => {
    if (hasUnsavedChanges(p)) { onNotify('info', '此供应商有未保存修改，请先点击「保存」后再拉取模型'); return; }
    const epoch = beginModelFetch(p.provider_id);
    try {
      const list = await api.fetchProviderModels(p.provider_id);
      if (finishModelFetch(p.provider_id, epoch, list)) onNotify('info', list.length > 0 ? `已拉取 ${list.length} 个模型，可在下方下拉快捷选择` : '端点连通，但未返回模型列表');
    } catch (err) { if (failModelFetch(p.provider_id, epoch)) onNotify('error', String(err)); }
  };

  return (
    <Card className="p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">翻译 API 与 Windows 凭据管理（keyring）</h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            API Key 由 Windows 凭据管理器保存。修改地址或看图授权后请先保存，再执行「测试连接」或「拉取模型」。
          </p>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            测试、拉取模型和翻译前会按已保存的启动命令启动离线的本机服务。测试连接优先检查模型列表；端点不支持时会发送一次 max_tokens=1 的 ping 请求，可能产生少量费用。通过测试不代表真实翻译或看图能力已验证。
          </p>
        </div>
        <Button size="sm" variant="outline" onClick={() => setAdding((v) => !v)}><Plus className="h-3.5 w-3.5" />新增供应商</Button>
      </div>

      {adding && (
        <ProviderAddForm
          existingProviders={providers}
          vlmSendNote={VLM_SEND_NOTE}
          onSaveProvider={async input => { const ok = await onSaveProvider(input); if (ok) setGroup(''); return ok; }}
          onCancel={() => setAdding(false)}
        />
      )}

      <p className="mt-4 text-[11px] leading-relaxed text-[var(--ink-muted)]">{VLM_SEND_NOTE}</p>

      {!providers.some((p) => p.provider_id === activeProviderId) && (
        <div role="alert" className="mt-3 flex flex-wrap items-center gap-2 rounded-lg border border-amber-500/40 bg-amber-500/5 p-3 text-xs text-[var(--ink-secondary)]">
          <span>当前默认翻译服务「{activeProviderId || '未设置'}」不存在，请重新选择。</span>
          {providers.length > 0 ? (
            <Select aria-label="重新选择默认翻译服务" value="" onChange={(e) => { if (e.target.value) void onSelectActiveProvider(e.target.value); }}>
              <option value="">选择已配置服务…</option>
              {providers.map((p) => <option key={p.provider_id} value={p.provider_id}>{p.name}</option>)}
            </Select>
          ) : (
            <Button size="sm" variant="outline" onClick={() => setAdding(true)}>添加翻译服务</Button>
          )}
        </div>
      )}

      <div className="mt-2 space-y-3">
        <div className="flex flex-wrap gap-2">{['', ...groups].map(g =>
          <Button key={g} size="sm" variant={g === group ? 'primary' : 'outline'} onClick={() => setGroup(g)}>
            {g || '全部服务'} ({providers.filter(p => !g || providerGroup(p.base_url) === g).length})
          </Button>)}</div>
        {providers.map((p) => {
          const baseUrl = draftUrls[p.provider_id] ?? p.base_url;
          const model = draftModels[p.provider_id] ?? p.model;
          const vlm = draftVlms[p.provider_id] ?? p.vlm_enabled;
          const disableThinking = draftDisableThinkings[p.provider_id] ?? p.disable_thinking;
          const apiKey = draftKeys[p.provider_id] ?? '';
          const launchCommand = draftLaunchCommands[p.provider_id] ?? p.launch_command ?? '';
          const isActive = activeProviderId === p.provider_id;
          const modelList = fetchedModels[p.provider_id] ?? [];
          const probe = probeStatus[p.provider_id];

          return (
            <div hidden={!!group && providerGroup(p.base_url) !== group} key={p.provider_id} className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold text-[var(--ink)]">{p.name}</span>
                  <Badge tone="neutral">{providerGroup(baseUrl)}</Badge>
                  {isActive && <Badge tone="accent">默认</Badge>}
                  {(p.provider_id === 'basalt-plan3-gemma4-26b' || p.provider_id === 'basalt-plan1b-qwen4-heretic') && <Badge tone="success">推荐</Badge>}
                  <Badge tone={p.has_secret ? 'success' : 'neutral'}>
                    <KeyRound className="h-3 w-3" />
                    {p.has_secret ? '凭据已存入' : '未设置 Key'}
                  </Badge>
                  <label className="flex items-center gap-1 text-xs text-[var(--ink-muted)] cursor-pointer" title={VLM_SEND_NOTE}>
                    <input type="checkbox" checked={vlm} onChange={(e) => updateVlm(p.provider_id, e.target.checked)} />
                    允许发送漫画预览图
                  </label>
                  <label className="flex items-center gap-1 text-xs text-[var(--ink-muted)] cursor-pointer" title={THINKING_NOTE}>
                    <input type="checkbox" checked={disableThinking} onChange={(e) => updateThinking(p.provider_id, e.target.checked)} />
                    关闭思考链
                  </label>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {onProviders && <ProviderVision p={p} dirty={hasUnsavedChanges(p)} update={onProviders} notify={onNotify} />}
                  <Button size="sm" variant="outline" disabled={busyProbePids[p.provider_id]} onClick={() => void handleTest(p)}>
                    <Wifi className="h-3.5 w-3.5" />
                    {busyProbePids[p.provider_id] ? '探测中...' : '测试连接'}
                  </Button>
                  <Button size="sm" variant="outline" disabled={busyModelsPids[p.provider_id]} onClick={() => void handleFetchModels(p)}>
                    <ListFilter className="h-3.5 w-3.5" />
                    {busyModelsPids[p.provider_id] ? '拉取中...' : '拉取模型'}
                  </Button>
                  {!isActive && (
                    <Button size="sm" variant="outline" onClick={() => void onSelectActiveProvider(p.provider_id)}>
                      <Check className="h-3.5 w-3.5" />
                      设为默认
                    </Button>
                  )}
                  {p.has_secret && (
                    <Button size="sm" variant="ghost" onClick={() => setClearingSecretPid(p.provider_id)}>
                      <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                      清除 Key
                    </Button>
                  )}
                  {!isActive && (
                    <Button size="sm" variant="ghost" onClick={() => setDeletingPid(p.provider_id)}>
                      <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                      删除
                    </Button>
                  )}
                  {isActive && (
                    <span title="先将其他服务设为默认，之后才能删除此服务">
                      <Button size="sm" variant="ghost" disabled>
                        <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                        删除
                      </Button>
                    </span>
                  )}
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={async () => {
                      const ok = await onSaveProvider({
                        provider_id: p.provider_id,
                        name: p.name,
                        base_url: baseUrl,
                        model,
                        vlm_enabled: vlm,
                        disable_thinking: disableThinking,
                        api_key: apiKey.trim() ? apiKey : null,
                        launch_command: launchCommand.trim() ? launchCommand.trim() : null,
                      });
                      if (ok) clearDraft(p.provider_id);
                    }}
                  >
                    <Save className="h-3.5 w-3.5" />
                    保存
                  </Button>
                </div>
              </div>

              {baseUrl.trim() !== p.base_url && <p role="status" className="mt-2 text-xs">端点已变更。请重新输入所需凭据，确认接收方后按需重新开启看图。</p>}
              {probe && (
                <p className={`mt-2 text-xs ${probe.ok ? 'text-[var(--success)]' : 'text-[var(--danger)]'}`}>
                  {probe.text}
                </p>
              )}

              <div className="mt-3 grid gap-2 md:grid-cols-3">
                <Input
                  aria-label="接口地址" value={baseUrl}
                  onChange={(e) => {
                    const nextUrl = e.target.value;
                    updateUrl(p.provider_id, nextUrl);
                  }}
                  placeholder="Base URL"
                />
                <div className="space-y-1.5">
                  <Input
                    aria-label="模型名" value={model}
                    onChange={(e) => updateModel(p.provider_id, e.target.value)}
                    placeholder="模型名"
                  />
                  {modelList.length > 0 && (
                    <Select
                      className="h-8 text-xs"
                      value={modelList.includes(model) ? model : ''}
                      onChange={(e) => {
                        if (e.target.value) {
                          updateModel(p.provider_id, e.target.value);
                        }
                      }}
                    >
                      <option value="">选择已拉取模型（{modelList.length} 个）...</option>
                      {modelList.map((m) => <option key={m} value={m}>{m}</option>)}
                    </Select>
                  )}
                </div>
                <Input
                  type="password"
                  aria-label="API Key" value={apiKey}
                  onChange={(e) => updateKey(p.provider_id, e.target.value)}
                  placeholder={p.has_secret && baseUrl.trim() === p.base_url ? '留空保留现有凭据，输入则更新' : p.has_secret ? '端点已变更，请重新输入 API Key' : '输入 API Key（本地服务可留空）'}
                />
                <Input disabled={!isLoopbackUrl(baseUrl)} aria-label="本机启动命令" value={launchCommand} onChange={(e) => updateLaunch(p.provider_id, e.target.value)} placeholder="启动命令（可选，仅回环地址执行；测试或翻译前未监听则自动拉起）" />
              </div>
            </div>
          );
        })}
      </div>

      <ConfirmDialog
        open={deletingPid !== null}
        title="确认删除该翻译供应商？"
        description={deletingPid ? `将移除供应商 ${deletingPid} 并同步清除 Windows 凭据管理器中保存的 API Key。` : ''}
        confirmLabel="确认删除"
        cancelLabel="取消"
        destructive
        onConfirm={async () => {
          const target = deletingPid;
          setDeletingPid(null);
          if (target) await onDeleteProvider(target);
        }}
        onCancel={() => setDeletingPid(null)}
      />
      <ConfirmDialog
        open={clearingSecretPid !== null}
        title="确认清除该供应商的 API Key？"
        description={clearingSecretPid ? `将从 Windows 凭据管理器中移除 ${clearingSecretPid} 已保存的密钥。` : ''}
        confirmLabel="确认清除"
        cancelLabel="取消"
        destructive
        onConfirm={async () => {
          const target = clearingSecretPid;
          setClearingSecretPid(null);
          if (target) {
            await onDeleteSecret(target);
            updateKey(target, '');
          }
        }}
        onCancel={() => setClearingSecretPid(null)}
      />
    </Card>
  );
}
