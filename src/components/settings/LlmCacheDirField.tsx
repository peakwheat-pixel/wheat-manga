import { useEffect, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { FolderOpen, RotateCcw } from 'lucide-react';

import { Button } from '@/components/ui/Button';
import { Input } from '@/components/ui/Input';

interface LlmCacheDirFieldProps {
  value: string;
  saveRevision?: number;
  onCommit: (next: string) => Promise<void>;
}

/** 本机模型服务（如 Basalt）临时缓存目录配置，避免高频写入系统盘 */
export function LlmCacheDirField({ value, saveRevision = 0, onCommit }: LlmCacheDirFieldProps) {
  const [draft, setDraft] = useState(value);
  const [picking, setPicking] = useState(false);

  useEffect(() => {
    setDraft(value);
  }, [value, saveRevision]);

  const trimmed = draft.trim();
  const dirty = trimmed !== value.trim();

  const pickDirectory = async () => {
    if (picking) return;
    setPicking(true);
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: '选择本机模型服务临时缓存目录',
      });
      if (typeof selected === 'string' && selected.trim()) {
        const next = selected.trim();
        setDraft(next);
        await onCommit(next);
      }
    } finally {
      setPicking(false);
    }
  };

  return (
    <div className="space-y-1.5 pt-1">
      <label className="block text-xs font-medium text-[var(--ink-secondary)]">
        本机模型服务临时缓存目录
      </label>
      <div className="flex flex-wrap items-center gap-2">
        <Input
          aria-label="本机模型服务临时缓存目录"
          className="min-w-[260px] flex-1"
          placeholder="留空则沿用启动脚本默认目录（如 E:\Temp\basalt）"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && dirty) {
              event.preventDefault();
              void onCommit(trimmed);
            }
          }}
        />
        <Button size="sm" variant="primary" disabled={!dirty} onClick={() => void onCommit(trimmed)}>
          保存
        </Button>
        <Button size="sm" variant="outline" disabled={picking} onClick={() => void pickDirectory()}>
          <FolderOpen className="h-3.5 w-3.5" />
          选择目录
        </Button>
        <Button
          size="sm"
          variant="ghost"
          disabled={!value.trim() && !trimmed}
          onClick={() => {
            setDraft('');
            void onCommit('');
          }}
        >
          <RotateCcw className="h-3.5 w-3.5" />
          恢复默认
        </Button>
      </div>
      <p className="text-[11px] text-[var(--ink-muted)]">
        用于重定向 Basalt 等自动启动本机服务的 TEMP/TMP 视觉缓存，避免高频写入 C 盘；修改后下次自动启动服务生效，并自动清理该目录下的旧 basalt-vision-* 缓存。
      </p>
    </div>
  );
}
