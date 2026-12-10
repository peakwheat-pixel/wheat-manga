import assert from 'node:assert/strict';
import { test } from 'node:test';

import { fontDisplayName, systemFontCssFamily } from '../../src/lib/fontFamily.ts';

test('fontDisplayName 用带子族名的显示名区分同族字重', () => {
  const regular = { name: 'Microsoft YaHei', display_name: 'Microsoft YaHei' };
  const bold = { name: 'Microsoft YaHei', display_name: 'Microsoft YaHei Bold' };
  assert.equal(fontDisplayName(regular), 'Microsoft YaHei');
  assert.equal(fontDisplayName(bold), 'Microsoft YaHei Bold');

  // 后端没给显示名（或只有空白）时退回族名
  assert.equal(fontDisplayName({ name: 'SimHei' }), 'SimHei');
  assert.equal(fontDisplayName({ name: 'SimHei', display_name: '  ' }), 'SimHei');
});

test('systemFontCssFamily 只用族名，不随字重变化', () => {
  assert.equal(systemFontCssFamily({ name: 'Microsoft YaHei' }), 'Microsoft YaHei');
  assert.equal(systemFontCssFamily({ name: 'msyh' }), 'Microsoft YaHei');
  assert.equal(systemFontCssFamily({ name: 'msyhl' }), 'Microsoft YaHei Light');
  assert.equal(systemFontCssFamily({ name: 'Some Local Font' }), 'Some Local Font');
});
