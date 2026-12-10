import { useState } from 'react';
import { FolderOpen, RefreshCw } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { fontDisplayName } from '@/lib/fontFamily';
import type { FontItem } from '@/lib/types';

interface FontsManageCardProps {
  fontsDir: string;
  fonts: FontItem[];
  onOpenFontsDir: () => void;
  onRescanFonts: () => void;
}

export function FontsManageCard({ fontsDir, fonts, onOpenFontsDir, onRescanFonts }: FontsManageCardProps) {
  const [showSystemFonts, setShowSystemFonts] = useState(false);
  const customFonts = fonts.filter((f) => f.source === 'custom');
  const systemFonts = fonts.filter((f) => f.source === 'system');

  return (
    <Card className="p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-base font-semibold text-[var(--ink)]">字体管理（外置 fonts/ + 系统字体）</h2>
          <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">{fontsDir}</p>
        </div>
        <div className="flex gap-2">
          <Button size="sm" variant="secondary" onClick={() => setShowSystemFonts((v) => !v)}>
            {showSystemFonts ? '收起系统字体' : `查看系统字体 (${systemFonts.length})`}
          </Button>
          <Button size="sm" variant="outline" onClick={onRescanFonts}>
            <RefreshCw className="h-3.5 w-3.5" />
            重新扫描字体
          </Button>
          <Button size="sm" variant="outline" onClick={onOpenFontsDir}>
            <FolderOpen className="h-3.5 w-3.5" />
            打开字体目录
          </Button>
        </div>
      </div>

      <div className="mt-3 flex flex-wrap gap-2">
        {customFonts.length === 0 ? (
          <span className="text-xs text-[var(--ink-muted)]">
            外置 fonts/ 暂无自定义字体（已扫描到 {systemFonts.length} 个系统字体；放入 .ttf/.otf 后点击「重新扫描字体」即可自动优先选用）。
          </span>
        ) : (
          customFonts.map((f) => (
            <Badge key={f.path} tone="accent">
              {f.name} ({f.format})
            </Badge>
          ))
        )}
      </div>

      {showSystemFonts && systemFonts.length > 0 && (
        <div className="mt-3 flex max-h-36 flex-wrap gap-1.5 overflow-y-auto border-t border-[var(--border)] pt-3">
          {systemFonts.slice(0, 80).map((f) => (
            <Badge key={f.path} tone="neutral">
              {fontDisplayName(f)}
            </Badge>
          ))}
          {systemFonts.length > 80 && (
            <span className="text-xs text-[var(--ink-muted)]">仅预览前 80 项，共 {systemFonts.length} 个系统字体</span>
          )}
        </div>
      )}
    </Card>
  );
}
