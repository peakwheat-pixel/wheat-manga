import { isLoopbackUrl } from './providerDraft';
import { useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';
import { validateProviderDraft } from '@/components/settings/providerDraft';
import type { ProviderConfig, SaveProviderInput } from '@/lib/types';

interface ProviderAddFormProps {
  existingProviders: ProviderConfig[];
  vlmSendNote: string;
  onSaveProvider: (input: SaveProviderInput) => Promise<boolean>;
  onCancel: () => void;
}

const THINKING_NOTE = '附带 reasoning_effort=off 跳过思考过程以提速（不支持时自动降级）。';

const PROVIDER_PRESETS = [
  {
    id: 'basalt-qwen4',
    label: 'Basalt · Qwen4-35B NVFP4',
    name: 'Basalt · Qwen4-35B NVFP4',
    base_url: 'http://127.0.0.1:8080/v1',
    model: 'Qwen4-35B-A3B',
    vlm_enabled: true,
    disable_thinking: true,
  },
  {
    id: 'ollama-local',
    label: 'Ollama 本地',
    name: '本地 Ollama',
    base_url: 'http://127.0.0.1:11434/v1',
    model: 'qwen3.5:9b',
    vlm_enabled: true,
    disable_thinking: true,
  },
  {
    id: 'deepseek',
    label: 'DeepSeek',
    name: 'DeepSeek 云端',
    base_url: 'https://api.deepseek.com/v1',
    model: 'deepseek-chat',
    vlm_enabled: false,
    disable_thinking: false,
  },
  {
    id: 'siliconflow',
    label: 'SiliconFlow',
    name: 'SiliconFlow 云端',
    base_url: 'https://api.siliconflow.cn/v1',
    model: 'Qwen/Qwen2.5-72B-Instruct',
    vlm_enabled: false,
    disable_thinking: false,
  },
  {
    id: 'gemini-openai',
    label: 'Gemini OpenAI 兼容',
    name: 'Gemini (OpenAI 兼容)',
    base_url: 'https://generativelanguage.googleapis.com/v1beta/openai',
    model: 'gemini-2.5-flash',
    vlm_enabled: false,
    disable_thinking: false,
  },
] as const;

export function ProviderAddForm({
  existingProviders,
  vlmSendNote,
  onSaveProvider,
  onCancel,
}: ProviderAddFormProps) {
  const [form, setForm] = useState({
    provider_id: '',
    name: '',
    base_url: 'https://api.openai.com/v1',
    model: '',
    vlm_enabled: false,
    disable_thinking: false,
    api_key: '',
    launch_command: '',
  });

  const existingIds = new Set(existingProviders.map((p) => p.provider_id));
  const validation = validateProviderDraft(form, existingIds);
  const [saving, setSaving] = useState(false);

  const applyPreset = (preset: (typeof PROVIDER_PRESETS)[number]) => {
    let candidateId: string = preset.id;
    let suffix = 2;
    while (existingIds.has(candidateId)) {
      candidateId = `${preset.id}-${suffix}`;
      suffix += 1;
    }
    setForm((s) => ({
      ...s,
      provider_id: candidateId,
      name: preset.name,
      base_url: preset.base_url,
      model: preset.model,
      vlm_enabled: preset.vlm_enabled,
      disable_thinking: preset.disable_thinking,
      api_key: '',
      launch_command: '',
    }));
  };

  const handleCreate = async () => {
    if (validation || saving) return;
    setSaving(true);
    try {
      const ok = await onSaveProvider({
        provider_id: form.provider_id.trim(),
        name: form.name.trim(),
        base_url: form.base_url.trim(),
        model: form.model.trim(),
        vlm_enabled: form.vlm_enabled,
        disable_thinking: form.disable_thinking,
        api_key: form.api_key.trim() ? form.api_key : null,
        launch_command: form.launch_command.trim() ? form.launch_command.trim() : null,
      });
      if (ok) onCancel();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="mt-3 space-y-2.5 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-3.5">
      <div className="flex flex-wrap items-center gap-1.5 text-xs">
        <span className="text-[var(--ink-muted)]">常用预设一键填充：</span>
        {PROVIDER_PRESETS.map((p) => (
          <Button key={p.id} size="sm" variant="outline" onClick={() => applyPreset(p)}>
            {p.label}
          </Button>
        ))}
      </div>

      <div className="grid gap-2 md:grid-cols-2">
        <Input value={form.provider_id} onChange={(e) => setForm((s) => ({ ...s, provider_id: e.target.value }))} placeholder="唯一标识 (如 deepseek-v3)" aria-label="供应商标识" />
        <Input value={form.name} onChange={(e) => setForm((s) => ({ ...s, name: e.target.value }))} placeholder="显示名称 (如 DeepSeek 云端)" />
      </div>
      <div className="grid gap-2 md:grid-cols-3">
        <Input value={form.base_url} onChange={(e) => setForm((s) => ({ ...s, base_url: e.target.value, vlm_enabled: false, api_key: '', launch_command: '' }))} placeholder="Base URL" aria-label="接口地址" />
        <Input value={form.model} onChange={(e) => setForm((s) => ({ ...s, model: e.target.value }))} placeholder="模型名" />
        <Input type="password" value={form.api_key} onChange={(e) => setForm((s) => ({ ...s, api_key: e.target.value }))} placeholder="API Key (可选)" />
      </div>
      <div className="space-y-1">
        <Input
          disabled={!isLoopbackUrl(form.base_url)} value={form.launch_command}
          onChange={(e) => setForm((s) => ({ ...s, launch_command: e.target.value }))}
          placeholder="启动命令（可选，如 C:\path\basalt.exe serve --port 8080）"
        />
        <p className="text-[10px] text-[var(--ink-muted)]">
          翻译前若该地址没有在监听，自动执行这条命令把本机服务拉起来，等端口就绪后再发请求；留空则不自动拉起。
          只有本机回环地址（127.0.0.1 / localhost）会执行命令。闲置后自动卸载模型，下次翻译时再次拉起。
        </p>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-3">
          <label className="flex items-center gap-1.5 text-xs text-[var(--ink-muted)] cursor-pointer" title={vlmSendNote}>
            <input type="checkbox" checked={form.vlm_enabled} onChange={(e) => setForm((s) => ({ ...s, vlm_enabled: e.target.checked }))} />
            允许发送漫画预览图
          </label>
          <label className="flex items-center gap-1.5 text-xs text-[var(--ink-muted)] cursor-pointer" title={THINKING_NOTE}>
            <input type="checkbox" checked={form.disable_thinking} onChange={(e) => setForm((s) => ({ ...s, disable_thinking: e.target.checked }))} />
            关闭思考链（reasoning_effort=off 提速）
          </label>
        </div>
        <div className="flex items-center gap-2">
          <Button size="sm" variant="ghost" onClick={onCancel}>取消</Button>
          <Button size="sm" disabled={Boolean(validation) || saving} variant="primary" onClick={() => void handleCreate()}>{saving ? '保存中…' : '添加并保存'}</Button>
        </div>
      </div>
      <p role={validation ? 'alert' : 'status'} className={`text-xs ${validation ? 'text-[var(--danger)]' : 'text-[var(--ink-muted)]'}`}>
        {validation ?? '更改接口地址后，看图权限会关闭。请核对接收端点，再手动允许发送漫画预览图。'}
      </p>
    </div>
  );
}
