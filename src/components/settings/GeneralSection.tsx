import { FolderOpen } from 'lucide-react';
import { Badge } from '@/components/ui/Badge';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Select } from '@/components/ui/Input';
import type { FontItem, PromptTemplateItem } from '@/lib/types';

interface GeneralSectionProps {
  settingsMap: Record<string, unknown>;
  fontsDir: string;
  fonts: FontItem[];
  templates: PromptTemplateItem[];
  onSetSetting: (key: string, value: unknown) => Promise<void>;
  onOpenFontsDir: () => void;
}

export function GeneralSection({
  settingsMap,
  fontsDir,
  fonts,
  templates,
  onSetSetting,
  onOpenFontsDir,
}: GeneralSectionProps) {
  const inpaintStrategy = String(settingsMap['inpaint.strategy'] ?? 'lama');
  const defaultSfx = String(settingsMap['default.sfx_policy'] ?? 'skip');

  return (
    <div className="space-y-4">
      <Card className="p-5">
        <h2 className="text-base font-semibold text-[var(--ink)]">流水线默认策略</h2>
        <div className="mt-3 grid gap-4 md:grid-cols-2">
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
        </div>
      </Card>

      <Card className="p-5">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-[var(--ink)]">外置漫画字体（fonts/）</h2>
            <p className="mt-1 text-xs text-[var(--ink-muted)] break-all">{fontsDir}</p>
          </div>
          <Button size="sm" variant="outline" onClick={onOpenFontsDir}>
            <FolderOpen className="h-3.5 w-3.5" />
            打开字体目录
          </Button>
        </div>

        <div className="mt-3 flex flex-wrap gap-2">
          {fonts.length === 0 ? (
            <span className="text-xs text-[var(--ink-muted)]">
              未发现外置字体，可直接把 .ttf / .otf 字体文件放入上述目录。
            </span>
          ) : (
            fonts.map((f) => (
              <Badge key={f.path} tone="neutral">
                {f.name} ({f.format})
              </Badge>
            ))
          )}
        </div>
      </Card>

      <Card className="p-5">
        <h2 className="text-base font-semibold text-[var(--ink)]">内置 Prompt 模板（prompt_templates）</h2>
        <div className="mt-3 grid gap-3 md:grid-cols-3">
          {templates.map((t) => (
            <div
              key={t.id}
              className="rounded-lg border border-[var(--border)] bg-[var(--bg)] p-3 text-xs"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-semibold text-[var(--ink)]">{t.name}</span>
                {t.is_builtin && <Badge tone="accent">内置</Badge>}
              </div>
              <p className="mt-1.5 text-[var(--ink-secondary)]">{t.system_prompt}</p>
            </div>
          ))}
        </div>
      </Card>
    </div>
  );
}
