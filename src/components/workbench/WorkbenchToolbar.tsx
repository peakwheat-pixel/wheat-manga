import { BookText, Play, RotateCcw, Square, Trash2 } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import type { PromptTemplateItem, ProviderConfig } from '@/lib/types';

interface WorkbenchToolbarProps {
  title: string;
  progressText: string | null;
  templates: PromptTemplateItem[];
  providers: ProviderConfig[];
  templateId: string;
  providerId: string;
  hasActivePage: boolean;
  running: boolean;
  onTemplateChange: (id: string) => void;
  onProviderChange: (id: string) => void;
  onRunBook: () => void;
  onRunPage: () => void;
  onRetryFailed: () => void;
  onCancel: () => void;
  onOpenGlossary: () => void;
  onReleaseVram: () => void;
}

export function WorkbenchToolbar({
  title,
  progressText,
  templates,
  providers,
  templateId,
  providerId,
  hasActivePage,
  running,
  onTemplateChange,
  onProviderChange,
  onRunBook,
  onRunPage,
  onRetryFailed,
  onCancel,
  onOpenGlossary,
  onReleaseVram,
}: WorkbenchToolbarProps) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <div>
        <h1 className="text-lg font-bold text-[var(--ink)]">工作台 · {title}</h1>
        <p className="text-xs text-[var(--ink-muted)]">
          {progressText ?? '7 阶段并行流水线（RF-DETR-seg + Hayai OCR + 颜色采样 + 外接 LLM || Candle 动态 LaMa）'}
        </p>
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Select className="h-8 text-xs" value={templateId} onChange={(e) => onTemplateChange(e.target.value)}>
          {templates.map((t) => (
            <option key={t.id} value={t.id}>模板：{t.name}</option>
          ))}
        </Select>
        <Select className="h-8 text-xs" value={providerId} onChange={(e) => onProviderChange(e.target.value)}>
          {providers.map((p) => (
            <option key={p.provider_id} value={p.provider_id}>{p.name}</option>
          ))}
        </Select>
        <Button size="sm" variant="primary" disabled={running} onClick={onRunBook}>
          <Play className="h-3.5 w-3.5" />
          整卷批翻
        </Button>
        {hasActivePage && (
          <Button size="sm" variant="secondary" disabled={running} onClick={onRunPage}>
            运行当前页
          </Button>
        )}
        <Button size="sm" variant="outline" disabled={running} onClick={onRetryFailed}>
          <RotateCcw className="h-3.5 w-3.5" />
          重跑失败页
        </Button>
        {running && (
          <Button size="sm" variant="danger" onClick={onCancel}>
            <Square className="h-3.5 w-3.5" />
            停止
          </Button>
        )}
        <Button size="sm" variant="outline" onClick={onOpenGlossary}>
          <BookText className="h-3.5 w-3.5" />
          术语表
        </Button>
        <Button size="sm" variant="ghost" onClick={onReleaseVram}>
          <Trash2 className="h-3.5 w-3.5" />
          释放显存
        </Button>
      </div>
    </div>
  );
}
