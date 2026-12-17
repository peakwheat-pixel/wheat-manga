import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  DEFAULT_WORKBENCH_PREFS,
  isBasaltProvider,
  parseWorkbenchPrefs,
  recommendedTemplateForProvider,
  resolveModeForProviderChange,
} from '../../src/lib/workbenchPrefs.ts';

test('parseWorkbenchPrefs 默认值与非法值回退正确', () => {
  assert.deepEqual(parseWorkbenchPrefs(null), DEFAULT_WORKBENCH_PREFS);

  const custom = parseWorkbenchPrefs({
    'workbench.default_view_mode': 'raw',
    'workbench.default_compare_mode': 'side_by_side',
    'workbench.default_show_text': false,
    'workbench.default_show_boxes': false,
    'workbench.default_show_issues': true,
  });
  assert.deepEqual(custom, {
    viewMode: 'raw',
    compareMode: 'side_by_side',
    showText: false,
    showBoxes: false,
    showIssues: true,
  });

  const invalid = parseWorkbenchPrefs({
    'workbench.default_view_mode': 'invalid',
    'workbench.default_compare_mode': 'unknown',
    'workbench.default_show_text': 'nope',
  });
  assert.deepEqual(invalid, DEFAULT_WORKBENCH_PREFS);
});

test('选择 Basalt 供应商自动默认切换错峰模式，其他供应商保留原模式', () => {
  const providers = [
    { provider_id: 'ollama-local', name: '本地 Ollama' },
    { provider_id: 'basalt-qwen4', name: 'Basalt · Qwen4-35B NVFP4' },
    { provider_id: 'custom-basalt', name: 'My Basalt Endpoint' },
  ];
  assert.equal(isBasaltProvider('basalt-qwen4', providers), true);
  assert.equal(isBasaltProvider('custom-basalt', providers), true);
  assert.equal(isBasaltProvider('ollama-local', providers), false);

  assert.equal(resolveModeForProviderChange('full', 'basalt-qwen4', providers), 'staggered');
  assert.equal(resolveModeForProviderChange('full', 'custom-basalt', providers), 'staggered');
  assert.equal(resolveModeForProviderChange('full', 'ollama-local', providers), 'full');
  assert.equal(resolveModeForProviderChange('detect', 'ollama-local', providers), 'detect');
  assert.equal(recommendedTemplateForProvider('basalt-plan3-gemma4-26b'), 'builtin-ja-casual');
  assert.equal(recommendedTemplateForProvider('basalt-plan1b-qwen4-heretic'), 'builtin-ko-webtoon');
  assert.equal(recommendedTemplateForProvider('basalt-plan1b-qwen4-heretic', 'ko'), 'builtin-ko-webtoon');
  assert.equal(recommendedTemplateForProvider('basalt-plan1b-qwen4-heretic', 'en'), 'builtin-en-webtoon');
  assert.equal(recommendedTemplateForProvider('ollama-local'), null);
});
