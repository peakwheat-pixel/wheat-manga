import { Button } from '@/components/ui/Button';
import { isBasaltProvider, recommendedTemplateForProvider } from '@/lib/workbenchPrefs';
import type { LanguageHint, ProviderConfig } from '@/lib/types';

interface BasaltPlanSwitcherProps {
  providers: ProviderConfig[];
  providerId: string;
  templateId?: string;
  languageHint?: LanguageHint;
  disabled?: boolean;
  onChange: (providerId: string) => void;
}

function compactPlanLabel(p: ProviderConfig): string {
  if (p.provider_id === 'basalt-plan3-gemma4-26b') return '日漫推荐 · Gemma4';
  if (p.provider_id === 'basalt-plan1b-qwen4-heretic') return '韩漫推荐 · Heretic';
  return p.name.replace(/^Basalt\s*[·\-:：]?\s*/i, '').trim() || p.model.replace(/^models\//, '') || p.provider_id;
}

/** 当用户配置了多个 Basalt 方案时，提供一键套用整套推荐方案（模型 + 模板 + 图文校对 + 错峰）的胶囊按钮。 */
export function BasaltPlanSwitcher({
  providers,
  providerId,
  templateId,
  languageHint,
  disabled = false,
  onChange,
}: BasaltPlanSwitcherProps) {
  const basaltProviders = providers.filter((p) => isBasaltProvider(p.provider_id, providers));
  if (basaltProviders.length < 2) return null;

  const hasPlan3 = basaltProviders.some((p) => p.provider_id === 'basalt-plan3-gemma4-26b');
  const hasPlan1b = basaltProviders.some((p) => p.provider_id === 'basalt-plan1b-qwen4-heretic');
  const suggestion =
    languageHint === 'ja' && hasPlan3 && providerId !== 'basalt-plan3-gemma4-26b'
      ? { id: 'basalt-plan3-gemma4-26b', label: '日漫建议切 Gemma4' }
      : languageHint === 'ko' && hasPlan1b && providerId !== 'basalt-plan1b-qwen4-heretic'
        ? { id: 'basalt-plan1b-qwen4-heretic', label: '韩漫建议切 Heretic' }
        : null;

  return (
    <div className="inline-flex flex-wrap items-center gap-1" role="group" aria-label="Basalt 方案切换">
      {basaltProviders.map((p) => {
        const active = p.provider_id === providerId;
        const recTpl = recommendedTemplateForProvider(p.provider_id);
        const synced = active && (!recTpl || !templateId || templateId === recTpl);
        const hint = p.provider_id.includes('plan3')
          ? '一键切换：Gemma4 + 日漫自然口语 + 图文校对'
          : p.provider_id.includes('plan1b')
            ? '一键切换：Heretic + 韩漫现代条漫 + 图文校对'
            : '';
        return (
          <Button
            key={p.provider_id}
            type="button"
            size="sm"
            variant={active ? 'primary' : 'outline'}
            className="h-6 rounded-full px-2.5 text-[11px] whitespace-nowrap"
            disabled={disabled}
            aria-pressed={active}
            title={`${p.name} (${p.model})${hint ? ` · ${hint}` : ''} · ${p.base_url}`}
            onClick={() => {
              if (!synced) onChange(p.provider_id);
            }}
          >
            {compactPlanLabel(p)}
          </Button>
        );
      })}
      {suggestion && (
        <button
          type="button"
          disabled={disabled}
          onClick={() => onChange(suggestion.id)}
          className="whitespace-nowrap rounded-full border border-emerald-500/40 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-700 hover:bg-emerald-500/20 disabled:opacity-50 cursor-pointer"
        >
          {suggestion.label}
        </button>
      )}
    </div>
  );
}
