import { useState } from 'react';
import { Check, FolderOpen, KeyRound, RefreshCw } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Card } from '@/components/ui/Card';
import { Input } from '@/components/ui/Input';
import type { ModelPluginInfo } from '@/lib/types';
import { formatBytes } from '@/lib/utils';

interface ModelsSectionProps {
  modelsDir: string;
  vramBudgetNote?: string;
  cudaStatusMessage?: string;
  models: ModelPluginInfo[];
  activeModels: Record<string, string>;
  onSelectActiveModel: (task: string, modelId: string) => void;
  onSaveHttpSecret: (modelId: string, apiKey: string, task: string) => Promise<boolean>;
  onDeleteHttpSecret: (modelId: string, task: string) => Promise<void>;
  onRefresh: () => void;
  onOpenDir: () => void;
}

const TASK_LABELS: Record<string, string> = {
  detector: '检测 (detector)',
  ocr: '识别 (ocr)',
  inpaint: '擦除 (inpaint)',
  upscale: '超分 (upscale)',
};

export function ModelsSection({
  modelsDir,
  vramBudgetNote,
  cudaStatusMessage,
  models,
  activeModels,
  onSelectActiveModel,
  onSaveHttpSecret,
  onDeleteHttpSecret,
  onRefresh,
  onOpenDir,
}: ModelsSectionProps) {
  const [tokenInputs, setTokenInputs] = useState<Record<string, string>>({});
  const [clearingSecret, setClearingSecret] = useState<{ id: string; task: string } | null>(null);
  return (
    <Card className="p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">外置模型插件（models/）</h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">{modelsDir}</p>
          {(cudaStatusMessage || vramBudgetNote) && (
            <p className="mt-1 text-xs text-[var(--ink-secondary)]">
              {[cudaStatusMessage, vramBudgetNote].filter(Boolean).join(' · ')}
            </p>
          )}
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="outline" onClick={onOpenDir}>
            <FolderOpen className="h-3.5 w-3.5" />
            打开目录
          </Button>
          <Button size="sm" variant="secondary" onClick={onRefresh}>
            <RefreshCw className="h-3.5 w-3.5" />
            重新扫描
          </Button>
        </div>
      </div>

      {models.length === 0 ? (
        <div className="mt-4 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-4 text-xs text-[var(--ink-muted)]">
          暂未扫描到外置模型。阶段 2 将在对应子目录放入 <code className="font-mono">model.json</code> 与权重文件后自动识别。
        </div>
      ) : (
        <div className="mt-4 grid gap-3 md:grid-cols-2">
          {models.map((m) => {
            const isActive = activeModels[m.task] === m.id;
            const inputKey = `${m.task}:${m.id}`;
            return (
              <div
                key={`${m.task}-${m.id}`}
                className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="text-sm font-medium text-[var(--ink)]">{m.name}</div>
                  <div className="flex items-center gap-1.5">
                    {isActive && <Badge tone="accent">当前指定</Badge>}
                    <Badge tone={m.weights_ready ? 'success' : 'danger'}>
                      {m.weights_ready ? '权重就绪' : '异常/缺失'}
                    </Badge>
                  </div>
                </div>
                <div className="mt-1.5 flex flex-wrap items-center justify-between gap-1.5 text-xs text-[var(--ink-muted)]">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge tone="neutral">{TASK_LABELS[m.task] ?? m.task}</Badge>
                    <Badge tone="accent">{m.backend}</Badge>
                    {m.sha256_verified === true && <Badge tone="success">SHA-256 已校验</Badge>}
                    {m.sha256_verified === false && <Badge tone="danger">SHA-256 不匹配</Badge>}
                    <span>{m.arch}</span>
                    {m.total_bytes > 0 && <span>· {formatBytes(m.total_bytes)}</span>}
                  </div>
                  {m.weights_ready && !isActive && (
                    <Button size="sm" variant="ghost" onClick={() => onSelectActiveModel(m.task, m.id)}>
                      <Check className="h-3 w-3" />
                      设为默认
                    </Button>
                  )}
                </div>
                {m.backend === 'http_plugin' && (
                  <div className="mt-2 space-y-1.5 border-t border-[var(--border)] pt-2">
                    <div className="flex items-center justify-between text-[11px]">
                      <span className="text-[var(--ink-muted)]">Bearer 凭据状态（Windows 凭据管理器）</span>
                      <Badge tone={m.has_secret ? 'success' : 'neutral'}>
                        {m.has_secret ? '凭据已配置' : '未配置凭据'}
                      </Badge>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <KeyRound className="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
                      <Input
                        type="password"
                        className="h-7 text-xs"
                        value={tokenInputs[inputKey] ?? ''}
                        placeholder={m.has_secret ? '已保存（输入新 Token 覆盖）' : '可选 Bearer Token（存 Windows 凭据管理器）'}
                        onChange={(e) => setTokenInputs((prev) => ({ ...prev, [inputKey]: e.target.value }))}
                      />
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={async () => {
                          const tok = (tokenInputs[inputKey] ?? '').trim();
                          if (!tok) return;
                          const saved = await onSaveHttpSecret(m.id, tok, m.task);
                          // 保存失败时保留输入，避免 keyring 写入失败后要重新去服务商控制台获取 Token
                          if (saved) setTokenInputs((prev) => ({ ...prev, [inputKey]: '' }));
                        }}
                      >
                        保存
                      </Button>
                      <Button size="sm" variant="ghost" onClick={() => setClearingSecret({ id: m.id, task: m.task })}>
                        清除
                      </Button>
                    </div>
                  </div>
                )}
                {m.error && <p className="mt-2 text-xs text-[var(--danger)]">{m.error}</p>}
              </div>
            );
          })}
        </div>
      )}
      <ConfirmDialog
        open={clearingSecret !== null}
        title="确认清除该插件的凭据？"
        description={clearingSecret ? `将从 Windows 凭据管理器中移除插件 ${clearingSecret.id} 已保存的 Bearer Token，之后相关的生成式重绘 / 超分请求会因缺少凭据而失败。` : ''}
        confirmLabel="确认清除"
        cancelLabel="取消"
        destructive
        onConfirm={async () => {
          const target = clearingSecret;
          setClearingSecret(null);
          if (target) await onDeleteHttpSecret(target.id, target.task);
        }}
        onCancel={() => setClearingSecret(null)}
      />
    </Card>
  );
}
