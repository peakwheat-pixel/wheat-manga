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

it('存在不少于两个 Basalt 方案时展示紧凑胶囊，并按书目语种提示一键切换', () => {
  const onChange = vi.fn();
  const providers = [
    makeProvider('basalt-plan3-gemma4-26b', 'Basalt · Gemma4（日漫推荐）', 'gemma4-26b-abliterated'),
    makeProvider('basalt-plan1b-qwen4-heretic', 'Basalt · Heretic（韩漫推荐）', 'qwen4-heretic-gptq'),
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

  const btn3 = screen.getByRole('button', { name: '日漫推荐 · Gemma4' });
  const btn1b = screen.getByRole('button', { name: '韩漫推荐 · Heretic' });
  expect(btn3.getAttribute('aria-pressed')).toBe('true');
  expect(btn1b.getAttribute('aria-pressed')).toBe('false');
  expect(screen.queryByText(/Google Gemini/)).toBeNull();

  // 模板已对齐时点击当前方案不重复触发
  fireEvent.click(btn3);
  expect(onChange).not.toHaveBeenCalled();

  const koSuggest = screen.getByRole('button', { name: '韩漫建议切 Heretic' });
  fireEvent.click(koSuggest);
  expect(onChange).toHaveBeenCalledWith('basalt-plan1b-qwen4-heretic');

  // 已选方案 1B 但模板仍是日漫模板时，点韩漫胶囊仍触发一键对齐模板
  rerender(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan1b-qwen4-heretic"
      templateId="builtin-ja-casual"
      languageHint="ko"
      onChange={onChange}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '韩漫推荐 · Heretic' }));
  expect(onChange).toHaveBeenCalledTimes(2);

  // 模板也已对齐韩漫模板后，再点击当前方案不再重复触发
  rerender(
    <BasaltPlanSwitcher
      providers={providers}
      providerId="basalt-plan1b-qwen4-heretic"
      templateId="builtin-ko-webtoon"
      languageHint="ja"
      onChange={onChange}
    />,
  );
  fireEvent.click(screen.getByRole('button', { name: '韩漫推荐 · Heretic' }));
  expect(onChange).toHaveBeenCalledTimes(2);

  const jaSuggest = screen.getByRole('button', { name: '日漫建议切 Gemma4' });
  fireEvent.click(jaSuggest);
  expect(onChange).toHaveBeenCalledWith('basalt-plan3-gemma4-26b');
});

it('运行中禁用切换且少于两个 Basalt 方案时不渲染', () => {
  const onChange = vi.fn();
  const single = [makeProvider('basalt-plan3-gemma4-26b', 'Basalt · Gemma4（日漫推荐）', 'gemma4-26b-abliterated')];
  const view = render(<BasaltPlanSwitcher providers={single} providerId="basalt-plan3-gemma4-26b" onChange={onChange} />);
  expect(screen.queryByRole('group', { name: 'Basalt 方案切换' })).toBeNull();
  view.unmount();

  const pair = [
    makeProvider('basalt-plan1b-qwen4-heretic', 'Basalt · Heretic（韩漫推荐）', 'qwen4-heretic-gptq'),
    ...single,
  ];
  render(<BasaltPlanSwitcher providers={pair} providerId="basalt-plan3-gemma4-26b" languageHint="ko" disabled onChange={onChange} />);
  expect((screen.getByRole('button', { name: '韩漫推荐 · Heretic' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: '韩漫建议切 Heretic' }) as HTMLButtonElement).disabled).toBe(true);
});
