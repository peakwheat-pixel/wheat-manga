import { useState } from 'react';
import { FolderOpen } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import type { FontItem } from '@/lib/types';

interface GeneralSectionProps {
  settingsMap: Record<string, unknown>;
  fontsDir: string;
  fonts: FontItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
  onOpenFontsDir: () => void;
}

export function GeneralSection({
  settingsMap,
  fontsDir,
  fonts,
  onSetSetting,
  onOpenFontsDir,
}: GeneralSectionProps) {
  const [showSystemFonts, setShowSystemFonts] = useState(false);
  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');
  const defaultSfx = String(settingsMap['default.sfx_policy'] ?? 'skip');
  const timeoutSecs = Number(settingsMap['translation.timeout_secs'] ?? 120);

  const customFonts = fonts.filter((f) => f.source === 'custom');
  const systemFonts = fonts.filter((f) => f.source === 'system');

  return (
    <div className="space-y-4">
      <Card className="p-5">
        <h2 className="text-base font-semibold text-[var(--ink)]">流水线默认策略</h2>
        <div className="mt-3 grid gap-4 md:grid-cols-3">
          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              擦除策略（inpaint.strategy）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={inpaintStrategy}
              onChange={(e) => onSetSetting('inpaint.strategy', e.target.value)}
            >
              <option value="lama">lama（默认：全走 Candle 动态 LaMa，防误遮）</option>
              <option value="auto">auto（自动：仅低方差气泡内走快填，其余走 LaMa）</option>
              <option value="solid_fill">solid_fill（纯色快填：仅手动显式开启）</option>
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              默认拟声词策略（sfx_policy）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={defaultSfx}
              onChange={(e) => onSetSetting('default.sfx_policy', e.target.value)}
            >
              <option value="skip">SKIP（默认跳过跨画面拟声词）</option>
              <option value="translate">TRANSLATE（一并识别并翻译）</option>
            </Select>
          </div>

          <div>
            <label className="block text-xs font-medium text-[var(--ink-secondary)]">
              翻译请求超时（秒）
            </label>
            <Select
              className="mt-1.5 w-full"
              value={String(timeoutSecs)}
              onChange={(e) => onSetSetting('translation.timeout_secs', Number(e.target.value))}
            >
              <option value="60">60 秒（快响应云端 API）</option>
              <option value="120">120 秒（默认，本地模型冷启动推荐）</option>
              <option value="240">240 秒（大模型/长上下文）</option>
              <option value="300">300 秒</option>
              <option value="600">600 秒</option>
            </Select>
          </div>
        </div>
      </Card>

      <Card className="p-5">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-[var(--ink)]">
              字体管理（外置 fonts/ + 系统字体）
            </h2>
            <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">{fontsDir}</p>
          </div>
          <div className="flex gap-2">
            <Button
              size="sm"
              variant="secondary"
              onClick={() => setShowSystemFonts((v) => !v)}
            >
              {showSystemFonts ? '收起系统字体' : `查看系统字体 (${systemFonts.length})`}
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
              外置 fonts/ 暂无自定义字体（已扫描到 {systemFonts.length} 个系统字体）。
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
                {f.name}
              </Badge>
            ))}
            {systemFonts.length > 80 && (
              <span className="text-xs text-[var(--ink-muted)]">
                仅预览前 80 项，共 {systemFonts.length} 个系统字体
              </span>
            )}
          </div>
        )}
      </Card>
    </div>
  );
}
