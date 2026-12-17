import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { BasaltPlanSwitcher } from '@/components/workbench/BasaltPlanSwitcher';
import { isBasaltProvider } from '@/lib/workbenchPrefs';
import type { ProviderConfig } from '@/lib/types';

afterEach(cleanup);

function makeProvider(provider_id: string, name: string, model: string): ProviderConfig {
  return {
    provider_id,
    name,
    base_url: 'http://127.0.0.1:8080/v1',
    model,
    vlm_enabled: true,
    disable_thinking: true,
    has_secret: false,
  };
}

it('isBasaltProvider 识别以 basalt 开头的新方案 ID', () => {
  const list = [makeProvider('basalt-plan3-gemma4-26b', 'Basalt · Gemma4（日漫推荐）', 'gemma4-26b-abliterated')];
  expect(isBasaltProvider('basalt-plan3-gemma4-26b', list)).toBe(true);
  expect(isBasaltProvider('ollama-local', list)).toBe(false);
});

it('存在不少于两个 Basalt 方案时拆分日漫、韩漫、英漫三个一键胶囊并绑定各自模板', () => {
  const onChange = vi.fn();
  const providers = [
    makeProvider('basalt-plan3-gemma4-26b', 'Basalt · Gemma4（日漫推荐）', 'gemma4-26b-abliterated'),
    makeProvider('basalt-plan1b-qwen4-heretic', 'Basalt · Heretic（韩/英漫推荐）', 'qwen4-heretic-gptq'),
    makeProvider('gemini-openai', 'Google Gemini', 'models/gemini-3.8-flash'),
  ];

  const { rerender } = render(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan3-gemma4-26b"
      templateId="builtin-ja-casual"
      languageHint="ko"
      onChange={onChange}
    />,
  );

  const btnJa = screen.getByRole('button', { name: '日漫推荐 · Gemma4' });
  const btnKo = screen.getByRole('button', { name: '韩漫推荐 · Heretic' });
  const btnEn = screen.getByRole('button', { name: '英漫推荐 · Heretic' });
  expect(btnJa.getAttribute('aria-pressed')).toBe('true');
  expect(btnKo.getAttribute('aria-pressed')).toBe('false');
  expect(btnEn.getAttribute('aria-pressed')).toBe('false');
  expect(screen.queryByText(/Google Gemini/)).toBeNull();

  // 模板已对齐时点击当前日漫胶囊不重复触发
  fireEvent.click(btnJa);
  expect(onChange).not.toHaveBeenCalled();

  // 点击英漫胶囊：即使书目语种未设 en，也显式切到 Heretic + 英文条漫模板
  fireEvent.click(btnEn);
  expect(onChange).toHaveBeenLastCalledWith('basalt-plan1b-qwen4-heretic', 'builtin-en-webtoon');

  // 点击韩漫建议胶囊：切到 Heretic + 韩漫模板
  fireEvent.click(screen.getByRole('button', { name: '韩漫建议切 Heretic' }));
  expect(onChange).toHaveBeenLastCalledWith('basalt-plan1b-qwen4-heretic', 'builtin-ko-webtoon');

  // 已选 Heretic 且挂着英文模板时：英漫胶囊高亮、韩漫胶囊未高亮，点韩漫胶囊可一键切回韩漫模板
  rerender(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan1b-qwen4-heretic"
      templateId="builtin-en-webtoon"
      languageHint="ko"
      onChange={onChange}
    />,
  );
  expect(screen.getByRole('button', { name: '英漫推荐 · Heretic' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: '韩漫推荐 · Heretic' }).getAttribute('aria-pressed')).toBe('false');
  fireEvent.click(screen.getByRole('button', { name: '韩漫建议切韩漫模板' }));
  expect(onChange).toHaveBeenLastCalledWith('basalt-plan1b-qwen4-heretic', 'builtin-ko-webtoon');

  // 已选 Heretic 且挂着韩漫模板时：韩漫胶囊高亮，日漫书目提示切 Gemma4
  rerender(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan1b-qwen4-heretic"
      templateId="builtin-ko-webtoon"
      languageHint="ja"
      onChange={onChange}
    />,
  );
  expect(screen.getByRole('button', { name: '韩漫推荐 · Heretic' }).getAttribute('aria-pressed')).toBe('true');
  const beforeCount = onChange.mock.calls.length;
  fireEvent.click(screen.getByRole('button', { name: '韩漫推荐 · Heretic' }));
  expect(onChange).toHaveBeenCalledTimes(beforeCount);

  fireEvent.click(screen.getByRole('button', { name: '日漫建议切 Gemma4' }));
  expect(onChange).toHaveBeenLastCalledWith('basalt-plan3-gemma4-26b', 'builtin-ja-casual');

  // 英漫书目下选成人/自定义模板时不误弹提示
  rerender(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan1b-qwen4-heretic"
      templateId="builtin-mature"
      languageHint="en"
      onChange={onChange}
    />,
  );
  expect(screen.queryByRole('button', { name: /建议切/ })).toBeNull();
});

it('运行中禁用切换且少于两个 Basalt 方案时不渲染', () => {
  const onChange = vi.fn();
  const single = [makeProvider('basalt-plan3-gemma4-26b', 'Basalt · Gemma4（日漫推荐）', 'gemma4-26b-abliterated')];
  const view = render(<BasaltPlanSwitcher providers={single} providerId="basalt-plan3-gemma4-26b" onChange={onChange} />);
  expect(screen.queryByRole('group', { name: 'Basalt 方案切换' })).toBeNull();
  view.unmount();

  const pair = [
    makeProvider('basalt-plan1b-qwen4-heretic', 'Basalt · Heretic（韩/英漫推荐）', 'qwen4-heretic-gptq'),
    ...single,
  ];
  render(<BasaltPlanSwitcher providers={pair} providerId="basalt-plan3-gemma4-26b" languageHint="en" disabled onChange={onChange} />);
  expect((screen.getByRole('button', { name: '韩漫推荐 · Heretic' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: '英漫推荐 · Heretic' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: '英漫建议切 Heretic' }) as HTMLButtonElement).disabled).toBe(true);
});
