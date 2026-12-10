// 工作台输入的回归测试：输入法组合期间不落库（NM-017）、样式数值按后端值域钳制（NM-065）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import type { RegionItem } from '../../src/lib/types.ts';
import { createDraftScheduler } from '../../src/components/workbench/draftScheduler.ts';
import {
  buildPreviewRegion,
  clampStyleDraft,
  resolveStepperInput,
  resolveStyleNumbers,
} from '../../src/components/workbench/numericInput.ts';

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** 与界面相同的防抖间隔；定时器用 Node 的，返回值按调度器的约定当作编号用 */
const schedulerFor = (commit: () => void) => createDraftScheduler(
  commit,
  400,
  (fn, ms) => setTimeout(fn, ms) as unknown as number,
  (id) => clearTimeout(id),
);

test('ime_composition_does_not_flush_draft：输入法组合期间的拼音串不落库，结束后只提交最终文本', async () => {
  const submitted: string[] = [];
  let draft = '';
  const scheduler = schedulerFor(() => submitted.push(draft));

  // 开始拼音组合，逐个字母往输入框里打
  scheduler.compositionStart();
  for (const piece of ['n', 'ni', 'ni ', 'ni h', 'ni hao']) {
    draft = piece;
    scheduler.schedule();
  }
  // 组合串在输入框里停留超过防抖间隔
  await sleep(500);
  assert.deepEqual(submitted, [], '拼音串不能被当成译文写进数据库');
  assert.equal(scheduler.composing, true);

  // 上屏最终文本并结束组合
  draft = '你好';
  scheduler.schedule();
  scheduler.compositionEnd();
  assert.equal(scheduler.composing, false);
  await sleep(100);
  assert.deepEqual(submitted, [], '结束后仍按防抖间隔提交');
  await sleep(400);
  assert.deepEqual(submitted, ['你好'], '只提交最终文本一次');
});

test('取消待发的提交后不再落库，之后的输入照常调度', async () => {
  const submitted: string[] = [];
  const scheduler = schedulerFor(() => submitted.push('saved'));
  scheduler.schedule();
  scheduler.compositionStart();
  scheduler.compositionEnd();
  scheduler.cancel();
  await sleep(450);
  assert.deepEqual(submitted, [], '取消后不再提交');
  // 之后的输入照常调度
  scheduler.schedule();
  await sleep(450);
  assert.deepEqual(submitted, ['saved']);
});

test('普通输入在停止输入一个防抖间隔后提交一次', async () => {
  const submitted: string[] = [];
  const scheduler = schedulerFor(() => submitted.push('saved'));
  scheduler.schedule();
  scheduler.schedule();
  scheduler.schedule();
  await sleep(150);
  assert.deepEqual(submitted, []);
  await sleep(350);
  assert.deepEqual(submitted, ['saved']);
});

const base = { id: 'r1', stroke_color: null } as unknown as RegionItem;
const draft = { fs: '', lh: '-5', ls: '0', rot: '0', tc: '#000000', sc: '#ffffff', sw: '0', bg: null };

test('样式数值按后端值域钳制：行高 -5 的预览、保存值与回写的草稿都是 0.8', () => {
  assert.equal(resolveStyleNumbers(draft).lineHeight, 0.8, '保存值');
  const preview = buildPreviewRegion(base, '译文', '原文', draft);
  assert.equal(preview.line_height, 0.8, '实时预览与待保存的是同一份');
  assert.equal(preview.manual_edited, true);
  assert.equal(clampStyleDraft(draft).lh, '0.8', '失焦后输入框回写成同一个值');
});

test('样式数值的上下限与后端一致，值域内的输入与留空的字段原样保留', () => {
  assert.equal(clampStyleDraft({ ...draft, lh: '999' }).lh, '3');
  assert.equal(clampStyleDraft({ ...draft, ls: '5' }).ls, '1');
  assert.equal(clampStyleDraft({ ...draft, ls: '-1' }).ls, '-0.2');
  assert.equal(clampStyleDraft({ ...draft, rot: '-999' }).rot, '-180');
  assert.equal(clampStyleDraft({ ...draft, rot: '999' }).rot, '180');
  assert.equal(clampStyleDraft({ ...draft, sw: '-1' }).sw, '0');
  assert.equal(clampStyleDraft({ ...draft, sw: '99' }).sw, '12');
  assert.equal(clampStyleDraft({ ...draft, fs: '999' }).fs, '240');
  assert.equal(clampStyleDraft({ ...draft, fs: '2' }).fs, '6');

  const kept = clampStyleDraft({ ...draft, lh: '1.3', ls: '0.05', rot: '-15', sw: '1.5', fs: '32' });
  assert.deepEqual([kept.lh, kept.ls, kept.rot, kept.sw, kept.fs], ['1.3', '0.05', '-15', '1.5', '32']);

  // 留空：字号表示自动，其余按默认值预览；输入框保持留空
  const blank = { ...draft, lh: '', ls: '', rot: '', sw: '' };
  assert.equal(clampStyleDraft(blank).lh, '');
  assert.equal(clampStyleDraft(blank).fs, '');
  assert.deepEqual(resolveStyleNumbers(blank), { fontSize: null, lineHeight: 1.25, letterSpacing: 0, rotation: 0, strokeWidth: 0 });
  // 不是数字的输入按默认值预览
  assert.equal(resolveStyleNumbers({ ...draft, lh: 'abc' }).lineHeight, 1.25);
});

test('步进输入框：清空或不是数字时保持原值，取整是可选的', () => {
  assert.equal(resolveStepperInput('', -20, 20), null);
  assert.equal(resolveStepperInput('   ', -20, 20), null);
  assert.equal(resolveStepperInput('abc', -20, 20), null);
  assert.equal(resolveStepperInput('5.4', -20, 20), 5, '默认取整，保持原有行为');
  assert.equal(resolveStepperInput('5.4', -20, 20, false), 5.4, '小数字段不取整');
  assert.equal(resolveStepperInput('99', -20, 20), 20);
  assert.equal(resolveStepperInput('-99', -20, 20), -20);
  assert.equal(resolveStepperInput(' +8 ', -20, 20), 8);
});
