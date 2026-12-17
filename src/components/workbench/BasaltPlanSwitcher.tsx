import { Button } from '@/components/ui/Button';
import { isBasaltProvider, recommendedTemplateForProvider } from '@/lib/workbenchPrefs';
import type { LanguageHint, ProviderConfig } from '@/lib/types';

interface BasaltPlanSwitcherProps {
  providers: ProviderConfig[];
  providerId: string;
  templateId?: string;
  languageHint?: LanguageHint;
  disabled?: boolean;
  onChange: (providerId: string, templateId?: string) => void;
}

interface PlanButton {
  key: string;
  provider: ProviderConfig;
  label: string;
  templateId?: string;
  hint: string;
  active: boolean;
}

const LANG_BUILTIN_TEMPLATES = new Set(['builtin-ja-casual', 'builtin-ko-webtoon', 'builtin-en-webtoon']);

function buildPlanButtons(providers: ProviderConfig[], providerId: string, templateId?: string): PlanButton[] {
  const buttons: PlanButton[] = [];
  for (const p of providers) {
    const isActiveProvider = p.provider_id === providerId;
    if (p.provider_id === 'basalt-plan3-gemma4-26b') {
      buttons.push({
        key: p.provider_id,
        provider: p,
        label: '日漫推荐 · Gemma4',
        templateId: 'builtin-ja-casual',
        hint: '一键切换：Gemma4 + 日漫自然口语 + 图文校对',
        active: isActiveProvider,
      });
    } else if (p.provider_id === 'basalt-plan1b-qwen4-heretic') {
      const isEnActive = isActiveProvider && templateId === 'builtin-en-webtoon';
      buttons.push(
        {
          key: `${p.provider_id}:ko`,
          provider: p,
          label: '韩漫推荐 · Heretic',
          templateId: 'builtin-ko-webtoon',
          hint: '一键切换：Heretic + 韩漫现代条漫 + 图文校对',
          active: isActiveProvider && !isEnActive,
        },
        {
          key: `${p.provider_id}:en`,
          provider: p,
          label: '英漫推荐 · Heretic',
          templateId: 'builtin-en-webtoon',
          hint: '一键切换：Heretic + 英文条漫自然口语 + 图文校对',
          active: isEnActive,
        },
      );
    } else {
      const label =
        p.name.replace(/^Basalt\s*[·\-:：]?\s*/i, '').trim() || p.model.replace(/^models\//, '') || p.provider_id;
      buttons.push({
        key: p.provider_id,
        provider: p,
        label,
        templateId: recommendedTemplateForProvider(p.provider_id) ?? undefined,
        hint: '',
        active: isActiveProvider,
      });
    }
  }
  return buttons;
}

function resolveSuggestion(
  languageHint: LanguageHint | undefined,
  providerId: string,
  templateId: string | undefined,
  hasPlan3: boolean,
  hasPlan1b: boolean,
): { id: string; templateId: string; label: string } | null {
  const isOtherLangTpl = (expected: string) =>
    Boolean(templateId && templateId !== expected && LANG_BUILTIN_TEMPLATES.has(templateId));
  if (languageHint === 'ja' && hasPlan3) {
    if (providerId !== 'basalt-plan3-gemma4-26b') {
      return { id: 'basalt-plan3-gemma4-26b', templateId: 'builtin-ja-casual', label: '日漫建议切 Gemma4' };
    }
    if (isOtherLangTpl('builtin-ja-casual')) {
      return { id: 'basalt-plan3-gemma4-26b', templateId: 'builtin-ja-casual', label: '日漫建议切日漫模板' };
    }
  }
  if (languageHint === 'ko' && hasPlan1b) {
    if (providerId !== 'basalt-plan1b-qwen4-heretic') {
      return { id: 'basalt-plan1b-qwen4-heretic', templateId: 'builtin-ko-webtoon', label: '韩漫建议切 Heretic' };
    }
    if (isOtherLangTpl('builtin-ko-webtoon')) {
      return { id: 'basalt-plan1b-qwen4-heretic', templateId: 'builtin-ko-webtoon', label: '韩漫建议切韩漫模板' };
    }
  }
  if (languageHint === 'en' && hasPlan1b) {
    if (providerId !== 'basalt-plan1b-qwen4-heretic') {
      return { id: 'basalt-plan1b-qwen4-heretic', templateId: 'builtin-en-webtoon', label: '英漫建议切 Heretic' };
    }
    if (isOtherLangTpl('builtin-en-webtoon')) {
      return { id: 'basalt-plan1b-qwen4-heretic', templateId: 'builtin-en-webtoon', label: '英漫建议切英文模板' };
    }
  }
  return null;
}

/** 当用户配置了多个 Basalt 方案时，提供日漫 / 韩漫 / 英漫一键套用推荐方案（模型 + 对应提示词 + 图文校对 + 错峰）的胶囊按钮。 */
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
  const suggestion = resolveSuggestion(languageHint, providerId, templateId, hasPlan3, hasPlan1b);
  const buttons = buildPlanButtons(basaltProviders, providerId, templateId);

  return (
    <div className="inline-flex flex-wrap items-center gap-1" role="group" aria-label="Basalt 方案切换">
      {buttons.map((btn) => {
        const synced = btn.active && (!btn.templateId || !templateId || templateId === btn.templateId);
        return (
          <Button
            key={btn.key}
            type="button"
            size="sm"
            variant={btn.active ? 'primary' : 'outline'}
            className="h-6 rounded-full px-2.5 text-[11px] whitespace-nowrap"
            disabled={disabled}
            aria-pressed={btn.active}
            title={`${btn.provider.name} (${btn.provider.model})${btn.hint ? ` · ${btn.hint}` : ''} · ${btn.provider.base_url}`}
            onClick={() => {
              if (!synced) onChange(btn.provider.provider_id, btn.templateId);
            }}
          >
            {btn.label}
          </Button>
        );
      })}
      {suggestion && (
        <button
          type="button"
          disabled={disabled}
          onClick={() => onChange(suggestion.id, suggestion.templateId)}
          className="whitespace-nowrap rounded-full border border-emerald-500/40 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-700 hover:bg-emerald-500/20 disabled:opacity-50 cursor-pointer"
        >
          {suggestion.label}
        </button>
      )}
    </div>
  );
}
