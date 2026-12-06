import { useState } from 'react';
import { Check, KeyRound, Plus, Save, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Input } from '@/components/ui/Input';
import type { ProviderConfig, SaveProviderInput } from '@/lib/types';

interface ProvidersSectionProps {
  providers: ProviderConfig[];
  activeProviderId: string;
  onSelectActiveProvider: (providerId: string) => Promise<void>;
  onSaveProvider: (input: SaveProviderInput) => Promise<boolean>;
  onDeleteProvider: (providerId: string) => Promise<void>;
  onDeleteSecret: (providerId: string) => Promise<void>;
}

/** 开启「VLM 看图」的实际行为，供手动开启前知情 */
const VLM_SEND_NOTE =
  '「VLM 看图」开启后，翻译时会把当前页缩放后的预览图（长边不超过 1024px 的 JPEG）随请求发送给该翻译端点；云端端点默认关闭，请按需手动开启。';

export function ProvidersSection({
  providers,
  activeProviderId,
  onSelectActiveProvider,
  onSaveProvider,
  onDeleteProvider,
  onDeleteSecret,
}: ProvidersSectionProps) {
  const [draftKeys, setDraftKeys] = useState<Record<string, string>>({});
  const [draftUrls, setDraftUrls] = useState<Record<string, string>>({});
  const [draftModels, setDraftModels] = useState<Record<string, string>>({});
  const [draftVlms, setDraftVlms] = useState<Record<string, boolean>>({});
  const [deletingPid, setDeletingPid] = useState<string | null>(null);
  const [clearingSecretPid, setClearingSecretPid] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [newForm, setNewForm] = useState({
    provider_id: '',
    name: '',
    base_url: 'https://api.openai.com/v1',
    model: '',
    vlm_enabled: false,
    api_key: '',
  });

  const clearDraft = (id: string) => {
    for (const set of [setDraftKeys, setDraftUrls, setDraftModels]) {
      set((cur) => { const next = { ...cur }; delete next[id]; return next; });
    }
    setDraftVlms((cur) => { const next = { ...cur }; delete next[id]; return next; });
  };
  const duplicate = providers.some((p) => p.provider_id === newForm.provider_id.trim());

  const handleCreate = async () => {
    const pid = newForm.provider_id.trim();
    if (duplicate || !pid || !newForm.name.trim()) return;
    const ok = await onSaveProvider({
      provider_id: pid,
      name: newForm.name.trim(),
      base_url: newForm.base_url.trim(),
      model: newForm.model.trim(),
      vlm_enabled: newForm.vlm_enabled,
      api_key: newForm.api_key.trim() ? newForm.api_key : null,
    });
    if (ok) {
      setNewForm({ provider_id: '', name: '', base_url: 'https://api.openai.com/v1', model: '', vlm_enabled: false, api_key: '' });
      setAdding(false);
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
            API Key 由 Windows 凭据管理器保存。未绑定端点的旧凭据请重新输入，或清除后重新保存。修改地址或看图授权后，请点击保存。
          </p>
        </div>
        <Button size="sm" variant="outline" onClick={() => setAdding((v) => !v)}>
          <Plus className="h-3.5 w-3.5" />
          新增供应商
        </Button>
      </div>

      {adding && (
        <div className="mt-3 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-3.5 space-y-2">
          <div className="grid gap-2 md:grid-cols-2">
            <Input value={newForm.provider_id} onChange={(e) => setNewForm((s) => ({ ...s, provider_id: e.target.value }))} placeholder="唯一标识 (如 deepseek-v3)" />
            <Input value={newForm.name} onChange={(e) => setNewForm((s) => ({ ...s, name: e.target.value }))} placeholder="显示名称 (如 DeepSeek 云端)" />
          </div>
          <div className="grid gap-2 md:grid-cols-3">
            <Input value={newForm.base_url} onChange={(e) => setNewForm((s) => ({ ...s, base_url: e.target.value }))} placeholder="Base URL" />
            <Input value={newForm.model} onChange={(e) => setNewForm((s) => ({ ...s, model: e.target.value }))} placeholder="模型名" />
            <Input type="password" value={newForm.api_key} onChange={(e) => setNewForm((s) => ({ ...s, api_key: e.target.value }))} placeholder="API Key (可选)" />
          </div>
          <div className="flex items-center justify-between">
            <label className="flex items-center gap-1.5 text-xs text-[var(--ink-muted)] cursor-pointer" title={VLM_SEND_NOTE}>
              <input type="checkbox" checked={newForm.vlm_enabled} onChange={(e) => setNewForm((s) => ({ ...s, vlm_enabled: e.target.checked }))} />
              启用 VLM 看图纠错
            </label>
            <div className="flex gap-2">
              <Button size="sm" variant="ghost" onClick={() => setAdding(false)}>取消</Button>
              {duplicate && <span role="alert">标识已存在，请改用新标识。</span>}
              <Button size="sm" disabled={duplicate} variant="primary" onClick={() => void handleCreate()}>添加并保存</Button>
            </div>
          </div>
        </div>
      )}

      <p className="mt-4 text-[11px] leading-relaxed text-[var(--ink-muted)]">{VLM_SEND_NOTE}</p>

      <div className="mt-2 space-y-3">
        {providers.map((p) => {
          const baseUrl = draftUrls[p.provider_id] ?? p.base_url;
          const model = draftModels[p.provider_id] ?? p.model;
          const vlm = draftVlms[p.provider_id] ?? p.vlm_enabled;
          const apiKey = draftKeys[p.provider_id] ?? '';
          const isActive = activeProviderId === p.provider_id;

          return (
            <div key={p.provider_id} className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold text-[var(--ink)]">{p.name}</span>
                  {isActive && <Badge tone="accent">默认</Badge>}
                  <Badge tone={p.has_secret ? 'success' : 'neutral'}>
                    <KeyRound className="h-3 w-3" />
                    {p.has_secret ? '凭据已存入' : '未设置 Key'}
                  </Badge>
                  <label className="flex items-center gap-1 text-xs text-[var(--ink-muted)] cursor-pointer" title={VLM_SEND_NOTE}>
                    <input
                      type="checkbox"
                      checked={vlm}
                      onChange={(e) => setDraftVlms((prev) => ({ ...prev, [p.provider_id]: e.target.checked }))}
                    />
                    VLM 看图
                  </label>
                </div>
                <div className="flex gap-2">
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
                        api_key: apiKey.trim() ? apiKey : null,
                      });
                      if (ok) {
                        clearDraft(p.provider_id);
                      }
                    }}
                  >
                    <Save className="h-3.5 w-3.5" />
                    保存
                  </Button>
                </div>
              </div>

              {baseUrl.trim() !== p.base_url && <p role="status" className="mt-2 text-xs">端点已变更。请重新输入所需凭据，确认接收方后按需重新开启看图。</p>}
              <div className="mt-3 grid gap-2 md:grid-cols-3">
                <Input value={baseUrl} onChange={(e) => {
                  const nextUrl = e.target.value;
                  setDraftUrls((prev) => ({ ...prev, [p.provider_id]: nextUrl }));
                  setDraftVlms((prev) => ({ ...prev, [p.provider_id]: false }));
                  setDraftKeys((prev) => ({ ...prev, [p.provider_id]: '' }));
                }} placeholder="Base URL" />
                <Input value={model} onChange={(e) => setDraftModels((prev) => ({ ...prev, [p.provider_id]: e.target.value }))} placeholder="模型名" />
                <Input
                  type="password"
                  value={apiKey}
                  onChange={(e) => setDraftKeys((prev) => ({ ...prev, [p.provider_id]: e.target.value }))}
                  placeholder={p.has_secret && baseUrl.trim() === p.base_url ? '留空保留现有凭据，输入则更新' : '输入 API Key（本地模型可留空）'}
                />
              </div>
            </div>
          );
        })}
      </div>

      <ConfirmDialog
        open={deletingPid !== null}
        title="确认删除该翻译供应商？"
        description={
          deletingPid
            ? `将移除供应商 ${deletingPid} 并同步清除 Windows 凭据管理器中保存的 API Key。`
            : ''
        }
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
