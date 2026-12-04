import { Check, FolderOpen, RefreshCw } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import type { ModelPluginInfo } from '@/lib/types';
import { formatBytes } from '@/lib/utils';

interface ModelsSectionProps {
  modelsDir: string;
  vramBudgetNote?: string;
  cudaStatusMessage?: string;
  models: ModelPluginInfo[];
  activeModels: Record<string, string>;
  onSelectActiveModel: (task: string, modelId: string) => void;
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
  onRefresh,
  onOpenDir,
}: ModelsSectionProps) {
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
                  {m.weights_ready && !isActive && m.task !== 'upscale' && (
                    <Button size="sm" variant="ghost" onClick={() => onSelectActiveModel(m.task, m.id)}>
                      <Check className="h-3 w-3" />
                      设为默认
                    </Button>
                  )}
                </div>
                {m.error && <p className="mt-2 text-xs text-[var(--danger)]">{m.error}</p>}
              </div>
            );
          })}
        </div>
      )}
    </Card>
  );
}
