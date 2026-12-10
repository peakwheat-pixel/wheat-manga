import { useState } from 'react';
import { Check, KeyRound, ListFilter, Plus, Save, Trash2, Wifi } from 'lucide-react';
import { ProviderAddForm } from '@/components/settings/ProviderAddForm';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input, Select } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { ProviderConfig, SaveProviderInput } from '@/lib/types';

interface ProvidersSectionProps {
  providers: ProviderConfig[];
  activeProviderId: string;
  onSelectActiveProvider: (providerId: string) => Promise<void>;
  onSaveProvider: (input: SaveProviderInput) => Promise<boolean>;
  onDeleteProvider: (providerId: string) => Promise<void>;
  onDeleteSecret: (providerId: string) => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

/** 开启「VLM 看图」的实际行为，供手动开启前知情 */
const VLM_SEND_NOTE =
  '「VLM 看图」开启后，翻译时会把当前页缩放后的预览图（长边不超过 1024px 的 JPEG）随请求发送给该翻译端点；云端端点默认关闭，请按需手动开启。';
const THINKING_NOTE = '附带 reasoning_effort=off 跳过思考过程以提速（后端不支持时自动降级）。';

function isLoopbackUrl(raw: string): boolean {
  try {
    const host = new URL(raw.trim()).hostname.toLowerCase();
    return host === '127.0.0.1' || host === 'localhost' || host === '::1' || host === '[::1]';
  } catch { return false; }
}

export function ProvidersSection({
  providers,
  activeProviderId,
  onSelectActiveProvider,
  onSaveProvider,
  onDeleteProvider,
  onDeleteSecret,
  onNotify,
}: ProvidersSectionProps) {
  const [draftKeys, setDraftKeys] = useState<Record<string, string>>({});
  const [draftUrls, setDraftUrls] = useState<Record<string, string>>({});
  const [draftModels, setDraftModels] = useState<Record<string, string>>({});
  const [draftVlms, setDraftVlms] = useState<Record<string, boolean>>({});
  const [draftDisableThinkings, setDraftDisableThinkings] = useState<Record<string, boolean>>({});
  const [draftLaunchCommands, setDraftLaunchCommands] = useState<Record<string, string>>({});
  const [fetchedModels, setFetchedModels] = useState<Record<string, string[]>>({});
  const [probeStatus, setProbeStatus] = useState<Record<string, { ok: boolean; text: string }>>({});
  const [busyProbePid, setBusyProbePid] = useState<string | null>(null);
  const [busyModelsPid, setBusyModelsPid] = useState<string | null>(null);
  const [deletingPid, setDeletingPid] = useState<string | null>(null);
  const [clearingSecretPid, setClearingSecretPid] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);

  const clearDraft = (id: string) => {
    for (const set of [setDraftKeys, setDraftUrls, setDraftModels, setDraftLaunchCommands]) {
      set((cur: Record<string, string>) => { const next = { ...cur }; delete next[id]; return next; });
    }
    for (const set of [setDraftVlms, setDraftDisableThinkings]) {
      set((cur: Record<string, boolean>) => { const next = { ...cur }; delete next[id]; return next; });
    }
  };

  const hasUnsavedEndpoint = (p: ProviderConfig) =>
    (draftUrls[p.provider_id] !== undefined && draftUrls[p.provider_id].trim() !== p.base_url) ||
    Boolean(draftKeys[p.provider_id]?.trim());

  const handleTest = async (p: ProviderConfig) => {
    if (hasUnsavedEndpoint(p)) {
      onNotify('info', '端点或密钥有未保存修改，请先点击「保存」后再测试连接');
      return;
    }
    setBusyProbePid(p.provider_id);
    try {
      const msg = await api.testProviderConnection(p.provider_id);
      setProbeStatus((prev) => ({ ...prev, [p.provider_id]: { ok: true, text: msg } }));
      onNotify('info', `${p.name}：${msg}`);
    } catch (err) {
      const text = String(err);
      setProbeStatus((prev) => ({ ...prev, [p.provider_id]: { ok: false, text } }));
      onNotify('error', text);
    } finally {
      setBusyProbePid(null);
    }
  };

  const handleFetchModels = async (p: ProviderConfig) => {
    if (hasUnsavedEndpoint(p)) {
      onNotify('info', '端点或密钥有未保存修改，请先点击「保存」后再拉取模型');
      return;
    }
    setBusyModelsPid(p.provider_id);
    try {
      const list = await api.fetchProviderModels(p.provider_id);
      setFetchedModels((prev) => ({ ...prev, [p.provider_id]: list }));
      onNotify('info', list.length > 0 ? `已拉取 ${list.length} 个模型，可在下方下拉快捷选择` : '端点连通，但未返回模型列表');
    } catch (err) {
      onNotify('error', String(err));
    } finally {
      setBusyModelsPid(null);
    }
  };

  return (
    <Card className="p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">
            翻译 API 与 Windows 凭据管理（keyring）
          </h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            API Key 由 Windows 凭据管理器保存。修改地址或看图授权后请先保存，再执行「测试连接」或「拉取模型」。
          </p>
        </div>
        <Button size="sm" variant="outline" onClick={() => setAdding((v) => !v)}>
          <Plus className="h-3.5 w-3.5" />
          新增供应商
        </Button>
      </div>

      {adding && (
        <ProviderAddForm
          existingProviders={providers}
          vlmSendNote={VLM_SEND_NOTE}
          onSaveProvider={onSaveProvider}
          onCancel={() => setAdding(false)}
        />
      )}

      <p className="mt-4 text-[11px] leading-relaxed text-[var(--ink-muted)]">{VLM_SEND_NOTE}</p>

      <div className="mt-2 space-y-3">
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
            <div key={p.provider_id} className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-semibold text-[var(--ink)]">{p.name}</span>
                  {isActive && <Badge tone="accent">默认</Badge>}
                  <Badge tone={p.has_secret ? 'success' : 'neutral'}>
                    <KeyRound className="h-3 w-3" />
                    {p.has_secret ? '凭据已存入' : '未设置 Key'}
                  </Badge>
                  <label className="flex items-center gap-1 text-xs text-[var(--ink-muted)] cursor-pointer" title={VLM_SEND_NOTE}>
                    <input type="checkbox" checked={vlm} onChange={(e) => setDraftVlms((prev) => ({ ...prev, [p.provider_id]: e.target.checked }))} />
                    VLM 看图
                  </label>
                  <label className="flex items-center gap-1 text-xs text-[var(--ink-muted)] cursor-pointer" title={THINKING_NOTE}>
                    <input type="checkbox" checked={disableThinking} onChange={(e) => setDraftDisableThinkings((prev) => ({ ...prev, [p.provider_id]: e.target.checked }))} />
                    关闭思考链
                  </label>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <Button size="sm" variant="outline" disabled={busyProbePid === p.provider_id} onClick={() => void handleTest(p)}>
                    <Wifi className="h-3.5 w-3.5" />
                    {busyProbePid === p.provider_id ? '探测中...' : '测试连接'}
                  </Button>
                  <Button size="sm" variant="outline" disabled={busyModelsPid === p.provider_id} onClick={() => void handleFetchModels(p)}>
                    <ListFilter className="h-3.5 w-3.5" />
                    {busyModelsPid === p.provider_id ? '拉取中...' : '拉取模型'}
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
                  value={baseUrl}
                  onChange={(e) => {
                    const nextUrl = e.target.value;
                    setDraftUrls((prev) => ({ ...prev, [p.provider_id]: nextUrl }));
                    setDraftVlms((prev) => ({ ...prev, [p.provider_id]: false }));
                    setDraftDisableThinkings((prev) => ({ ...prev, [p.provider_id]: isLoopbackUrl(nextUrl) }));
                    setDraftKeys((prev) => ({ ...prev, [p.provider_id]: '' }));
                  }}
                  placeholder="Base URL"
                />
                <div className="space-y-1.5">
                  <Input
                    value={model}
                    onChange={(e) => setDraftModels((prev) => ({ ...prev, [p.provider_id]: e.target.value }))}
                    placeholder="模型名"
                  />
                  {modelList.length > 0 && (
                    <Select
                      className="h-8 text-xs"
                      value={modelList.includes(model) ? model : ''}
                      onChange={(e) => {
                        if (e.target.value) {
                          setDraftModels((prev) => ({ ...prev, [p.provider_id]: e.target.value }));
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
                  value={apiKey}
                  onChange={(e) => setDraftKeys((prev) => ({ ...prev, [p.provider_id]: e.target.value }))}
                  placeholder={p.has_secret && baseUrl.trim() === p.base_url ? '留空保留现有凭据，输入则更新' : '输入 API Key（本地模型可留空）'}
                />
                <Input value={launchCommand} onChange={(e) => setDraftLaunchCommands((prev) => ({ ...prev, [p.provider_id]: e.target.value }))} placeholder="启动命令（可选，仅回环地址执行；翻译前未监听则自动拉起）" />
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
          if (target) { clearDraft(target); await onDeleteProvider(target); }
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
          if (target) await onDeleteSecret(target);
        }}
        onCancel={() => setClearingSecretPid(null)}
      />
    </Card>
  );
}
