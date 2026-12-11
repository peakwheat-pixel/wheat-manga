// 第 6 节前端条目的回归：N23（设置项输入框清空不留 0）、N14（旧系统字体名兼容）。
// 纯函数，用 `node --test` 直接跑 TypeScript 源码
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { resolveSettingNumber } from '../../src/components/workbench/numericInput.ts';
import { resolveLegacySystemFontFamily, resolveRegionFontFamily, systemFontCssFamily } from '../../src/lib/fontFamily.ts';

test('清空或非数字的设置项输入保持原值，不落成下限', () => {
  const range = { min: 8, max: 180 };
  // 修复前 Number('') = 0，再钳到 min 就写进了 8
  assert.equal(resolveSettingNumber('', range.min, range.max), null);
  assert.equal(resolveSettingNumber('   ', range.min, range.max), null);
  assert.equal(resolveSettingNumber('abc', range.min, range.max), null);
  assert.equal(resolveSettingNumber('Infinity', range.min, range.max), null);

  // 正常值与越界值照旧：钳制到值域内
  assert.equal(resolveSettingNumber('26', range.min, range.max), 26);
  assert.equal(resolveSettingNumber('1', range.min, range.max), 8);
  assert.equal(resolveSettingNumber('999', range.min, range.max), 180);
  assert.equal(resolveSettingNumber('2.8', 0.8, 3), 2.8);
});

test('旧版本保存的系统字体文件名 stem 能被还原成当前族名', () => {
  const fonts = [
    { name: 'Microsoft YaHei', display_name: 'Microsoft YaHei', filename: 'msyh.ttc', path: '', format: 'ttc', source: 'system' },
    { name: 'Source Han Sans SC', display_name: 'Source Han Sans SC', filename: 'SourceHanSansSC-Regular.otf', path: '', format: 'otf', source: 'system' },
  ];
  // 文件名 stem（旧值）→ 当前应存的族名
  assert.equal(resolveLegacySystemFontFamily('msyh', fonts), 'Microsoft YaHei');
  assert.equal(resolveLegacySystemFontFamily('SourceHanSansSC-Regular', fonts), 'Source Han Sans SC');
  // 内置映射表里的小写文件名同样能换
  assert.equal(resolveLegacySystemFontFamily('MSYH', fonts), 'Microsoft YaHei');
  // 新值（本来就是族名）原样返回，解析行为不变
  assert.equal(resolveLegacySystemFontFamily('Microsoft YaHei', fonts), 'Microsoft YaHei');
  // 既不是 stem 也不在映射表里：原样返回，不做猜测
  assert.equal(resolveLegacySystemFontFamily('Some Local Font', fonts), 'Some Local Font');
  assert.equal(resolveLegacySystemFontFamily('', fonts), '');

  // 最终 CSS 栈里用的是族名，不是文件名
  const stack = resolveRegionFontFamily('SourceHanSansSC-Regular', fonts);
  assert.ok(stack.startsWith('"Source Han Sans SC"'), stack);
  assert.equal(systemFontCssFamily({ name: 'msyh' }), 'Microsoft YaHei');
});
