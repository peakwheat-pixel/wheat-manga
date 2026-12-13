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
  onSaveHttpSecret: (modelId: string, apiKey: string, task: string, endpoint: string, withoutKey: boolean) => Promise<boolean>;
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

function pluginOrigin(model: ModelPluginInfo) {
  try { return new URL(String(model.defaults?.endpoint)).origin; }
  catch { return '无效地址'; }
}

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
  const [grant, setGrant] = useState<ModelPluginInfo | null>(null);
  const [selecting, setSelecting] = useState<ModelPluginInfo | null>(null);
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
          <Button size="sm" variant="secondary" onClick={() => { setTokenInputs({}); onRefresh(); }}>
            <RefreshCw className="h-3.5 w-3.5" />
            重新扫描
          </Button>
        </div>
      </div>

      <p className="mt-3 text-xs text-[var(--ink-muted)]">指定模型用于后续任务。权重检查不代表引擎已加载或推理成功。取消指定后自动选模，超分没有可用本地模型时可能选用 HTTP 插件。</p>
      {Object.entries(activeModels).filter(([, id]) => id).map(([task, id]) => (
        <div key={task} className="mt-2 flex flex-wrap items-center gap-2 text-xs">
          <span>{TASK_LABELS[task]} · {id}</span>
          {!models.some((m) => m.task === task && m.id === id && m.weights_ready && m.sha256_verified !== false && (m.backend !== 'http_plugin' || m.authorized)) &&
            <span className="text-[var(--danger)]">指定模型缺失或不可用</span>}
          <Button size="sm" variant="ghost" onClick={() => onSelectActiveModel(task, '')}>取消指定</Button>
        </div>
      ))}
      {models.length === 0 ? (
        <div className="mt-4 rounded-lg border border-dashed border-[var(--border)] bg-[var(--bg)] p-4 text-xs text-[var(--ink-muted)]">
          暂未扫描到外置模型。请在对应任务的模型子目录放入 <code className="font-mono">model.json</code> 与权重文件，然后重新扫描。
        </div>
      ) : (
        <div className="mt-4 grid gap-3 md:grid-cols-2">
          {models.map((m) => {
            const isActive = activeModels[m.task] === m.id;
            const inputKey = `${m.task}:${m.id}`;
            return (
              <div
                key={`${m.task}-${m.id}-${m.dir_path}`}
                className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="text-sm font-medium text-[var(--ink)]">{m.name}</div>
                  <div className="flex items-center gap-1.5">
                    {isActive && <Badge tone="accent">当前指定</Badge>}
                    <Badge tone={m.weights_ready ? 'success' : 'danger'}>
                      {m.weights_ready ? (m.backend === 'http_plugin' ? '配置已识别' : '权重就绪') : '异常/缺失'}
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
                  {m.weights_ready && m.sha256_verified !== false && !isActive && (
                    <Button size="sm" variant="ghost" disabled={m.backend === 'http_plugin' && !m.authorized} onClick={() => m.backend === 'http_plugin' ? setSelecting(m) : onSelectActiveModel(m.task, m.id)}>
                      <Check className="h-3 w-3" />
                      设为默认
                    </Button>
                  )}
                </div>
                {m.backend === 'http_plugin' && m.weights_ready && (
                  <div className="mt-2 space-y-1.5 border-t border-[var(--border)] pt-2">
                    <p className="text-xs">插件服务 · {pluginOrigin(m)}　使用时会向此服务发送图像数据。</p>
                    <div className="flex items-center justify-between text-[11px]">
                      <span className="text-[var(--ink-muted)]">服务授权（Windows 凭据管理器）</span>
                      <Badge tone={m.has_secret ? 'success' : 'neutral'}>
                        {m.has_secret ? '已保存 Token' : m.authorized ? '已允许无密钥访问' : '需先授权'}
                      </Badge>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <KeyRound className="h-3.5 w-3.5 shrink-0 text-[var(--ink-muted)]" />
                      <Input
                        aria-label={`${m.name} 的插件凭据`} type="password"
                        className="h-7 text-xs"
                        value={tokenInputs[inputKey] ?? ''}
                        placeholder={m.has_secret ? '已保存（输入新 Token 覆盖）' : '输入 Bearer Token'}
                        onChange={(e) => setTokenInputs((prev) => ({ ...prev, [inputKey]: e.target.value }))}
                      />
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={!tokenInputs[inputKey]?.trim()}
                        onClick={async () => {
                          const tok = (tokenInputs[inputKey] ?? '').trim();
                          if (!tok) return;
                          const saved = await onSaveHttpSecret(m.id, tok, m.task, String(m.defaults?.endpoint), false);
                          // 保存失败时保留输入，避免 keyring 写入失败后要重新去服务商控制台获取 Token
                          if (saved) setTokenInputs((prev) => ({ ...prev, [inputKey]: '' }));
                        }}
                      >
                        保存
                      </Button>
                      {!m.authorized && <Button size="sm" variant="outline" disabled={!!tokenInputs[inputKey]?.trim()}
                        onClick={() => setGrant(m)}>无密钥授权</Button>}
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
      <ConfirmDialog open={!!grant} title="允许无密钥访问图像服务？"
        description={grant ? `使用插件 ${grant.id} 时会将图像发送至 ${pluginOrigin(grant)}。仅在信任此服务且无需 Token 时授权。` : ''}
        confirmLabel="允许访问" onCancel={() => setGrant(null)}
        onConfirm={() => {
          if (grant) void onSaveHttpSecret(grant.id, '', grant.task, String(grant.defaults?.endpoint), true);
          setGrant(null);
        }} />
      <ConfirmDialog open={!!selecting} title="设为默认图像服务？"
        description={selecting ? `后续使用此插件时会将图像数据发送至 ${pluginOrigin(selecting)}。请确认你信任该服务。` : ''}
        confirmLabel="设为默认" onCancel={() => setSelecting(null)}
        onConfirm={() => {
          if (selecting) onSelectActiveModel(selecting.task, selecting.id);
          setSelecting(null);
        }} />
      <ConfirmDialog
        open={clearingSecret !== null}
        title="清除插件凭据与授权？"
        description={clearingSecret ? `将从 Windows 凭据管理器中移除插件 ${clearingSecret.id} 的凭据与授权。远程服务需重新授权，本机回环服务仍可无密钥访问。` : ''}
        confirmLabel="确认清除"
        cancelLabel="取消"
        destructive
        onConfirm={async () => {
          const target = clearingSecret;
          setClearingSecret(null);
          if (target) {
            setTokenInputs((prev) => ({ ...prev, [`${target.task}:${target.id}`]: '' }));
            await onDeleteHttpSecret(target.id, target.task);
          }
        }}
        onCancel={() => setClearingSecret(null)}
      />
    </Card>
  );
}
