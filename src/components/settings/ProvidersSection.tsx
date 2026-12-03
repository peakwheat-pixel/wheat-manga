import { useState } from 'react';
import { KeyRound, Save, Trash2 } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input } from '@/components/ui/Input';
import type { ProviderConfig, SaveProviderInput } from '@/lib/types';

interface ProvidersSectionProps {
  providers: ProviderConfig[];
  onSaveProvider: (input: SaveProviderInput) => Promise<void>;
  onDeleteSecret: (providerId: string) => Promise<void>;
}

export function ProvidersSection({
  providers,
  onSaveProvider,
  onDeleteSecret,
}: ProvidersSectionProps) {
  const [draftKeys, setDraftKeys] = useState<Record<string, string>>({});
  const [draftUrls, setDraftUrls] = useState<Record<string, string>>({});
  const [draftModels, setDraftModels] = useState<Record<string, string>>({});

  return (
    <Card className="p-5">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">
            翻译 API 与 Windows 凭据管理（keyring）
          </h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)]">
            所有 API Key 均通过 Rust keyring 存入 Windows 凭据管理器，绝不写入 SQLite 或 JSON 明文。
          </p>
        </div>
      </div>

      <div className="mt-4 space-y-3">
        {providers.map((p) => {
          const baseUrl = draftUrls[p.provider_id] ?? p.base_url;
          const model = draftModels[p.provider_id] ?? p.model;
          const apiKey = draftKeys[p.provider_id] ?? '';

          return (
            <div
              key={p.provider_id}
              className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3.5"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold text-[var(--ink)]">{p.name}</span>
                  <Badge tone={p.has_secret ? 'success' : 'neutral'}>
                    <KeyRound className="h-3 w-3" />
                    {p.has_secret ? '凭据已存入' : '未设置 Key'}
                  </Badge>
                  {p.vlm_enabled && <Badge tone="accent">支持 VLM 看图</Badge>}
                </div>
                <div className="flex gap-2">
                  {p.has_secret && (
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => onDeleteSecret(p.provider_id)}
                    >
                      <Trash2 className="h-3.5 w-3.5 text-[var(--danger)]" />
                      清除 Key
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={async () => {
                      await onSaveProvider({
                        provider_id: p.provider_id,
                        name: p.name,
                        base_url: baseUrl,
                        model,
                        vlm_enabled: p.vlm_enabled,
                        api_key: apiKey.trim() ? apiKey : null,
                      });
                      setDraftKeys((prev) => ({ ...prev, [p.provider_id]: '' }));
                    }}
                  >
                    <Save className="h-3.5 w-3.5" />
                    保存
                  </Button>
                </div>
              </div>

              <div className="mt-3 grid gap-2 md:grid-cols-3">
                <Input
                  value={baseUrl}
                  onChange={(e) =>
                    setDraftUrls((prev) => ({ ...prev, [p.provider_id]: e.target.value }))
                  }
                  placeholder="Base URL (如 http://127.0.0.1:11434/v1)"
                />
                <Input
                  value={model}
                  onChange={(e) =>
                    setDraftModels((prev) => ({ ...prev, [p.provider_id]: e.target.value }))
                  }
                  placeholder="模型名 (如 qwen3.5:9b)"
                />
                <Input
                  type="password"
                  value={apiKey}
                  onChange={(e) =>
                    setDraftKeys((prev) => ({ ...prev, [p.provider_id]: e.target.value }))
                  }
                  placeholder={p.has_secret ? '留空保留现有凭据，输入则更新' : '输入 API Key（本地模型可留空）'}
                />
              </div>
            </div>
          );
        })}
      </div>
    </Card>
  );
}
