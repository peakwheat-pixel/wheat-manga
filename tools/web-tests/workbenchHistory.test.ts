// 工作台撤销历史、排队保存与三锁前置检查的回归测试（node --test，直接运行 TypeScript 源码）
import assert from 'node:assert/strict';
import { test } from 'node:test';

import type { RegionItem } from '../../src/lib/types.ts';
import { PageHistoryStore, MAX_HISTORY_PAGES, MAX_HISTORY_STEPS } from '../../src/components/workbench/pageHistoryStore.ts';
import { runRegionJob } from '../../src/components/workbench/regionJob.ts';
import { drainQueue } from '../../src/components/workbench/regionUpdateQueue.ts';
import { selectionHasLockedRegion } from '../../src/components/workbench/regionLockCheck.ts';
import { isStaleHistoryError, stripStaleHistoryPrefix } from '../../src/components/workbench/historyErrors.ts';
import { createMessageThrottle } from '../../src/components/workbench/progressThrottle.ts';
import { currentActivity } from '../../src/lib/workbenchActivity.ts';

function regionsWith(...texts: string[]): RegionItem[] {
  return texts.map((text, i) => ({ id: `r${i + 1}`, translated_text: text, manual_edited: false } as unknown as RegionItem));
}

function snapshot(...texts: string[]) {
  return { regions: regionsWith(...texts), links: [] };
}

function textsOf(snapshotValue: { regions: RegionItem[] } | null): Array<string | undefined> {
  return (snapshotValue?.regions ?? []).map((r) => r.translated_text);
}

test('history_keeps_prior_steps_after_region_job：单框重译后此前的精修仍可撤销', async () => {
  const store = new PageHistoryStore();
  // 数据库里这一页的气泡
  let db = regionsWith('机器译文 1', '机器译文 2');
  // 第 1、2 步精修：每次改动之前入栈
  store.push('p1', { regions: db, links: [] });
  db = regionsWith('人工改好的译文 1', '机器译文 2');
  store.push('p1', { regions: db, links: [] });
  db = regionsWith('人工改好的译文 1', '人工改好的译文 2');
  assert.equal(store.undoDepth('p1'), 2);

  // 单框重译：与界面相同的编排——变更前取快照，成功后作为一步入栈
  await runRegionJob('r1', 'external',
    async () => { db = regionsWith('重新翻译的译文 1', '人工改好的译文 2'); },
    '单框重译完成',
    {
      blocked: false,
      setBusy: () => undefined,
      capture: () => ({ pageId: 'p1', regions: db, links: [] }),
      onDone: (before, kind) => { if (before) store.push('p1', before, kind); },
      reload: async () => undefined,
      notify: () => undefined,
    });

  assert.equal(currentActivity(), null, '任务结束后活动槽位要释放');
  assert.equal(store.undoDepth('p1'), 3, '重译这一步入栈，此前两步不能丢');
  assert.equal(store.peekUndoKind('p1'), 'external');
  // 撤销重译：恢复重译前的译文
  assert.deepEqual(textsOf(store.peekUndo('p1')), ['人工改好的译文 1', '人工改好的译文 2']);
  store.commitUndo('p1', { regions: db, links: [] });
  assert.equal(store.undoDepth('p1'), 2, '此前的精修还能继续撤销');
  assert.deepEqual(textsOf(store.peekUndo('p1')), ['人工改好的译文 1', '机器译文 2'], '再撤销一步回到第 2 步精修之前');
  assert.equal(store.canRedo('p1'), true, '撤销之后可以重做');
});

test('笔刷与重擦记为底图步骤，撤销时能据此跳过写回', async () => {
  const store = new PageHistoryStore();
  store.push('p1', snapshot('人工译文'));
  await runRegionJob('r1', 'pixels', async () => undefined, '重擦完成', {
    blocked: false,
    setBusy: () => undefined,
    capture: () => ({ pageId: 'p1', ...snapshot('人工译文') }),
    onDone: (before, kind) => { if (before) store.push('p1', before, kind); },
    reload: async () => undefined,
    notify: () => undefined,
  });
  assert.equal(store.undoDepth('p1'), 2);
  assert.equal(store.peekUndoKind('p1'), 'pixels');
});

test('单框任务失败时提示错误并释放活动槽位，失败的那次不入栈', async () => {
  const store = new PageHistoryStore();
  const notes: string[] = [];
  await runRegionJob('r1', 'external', async () => { throw new Error('模型未就绪'); }, '完成', {
    blocked: false,
    setBusy: () => undefined,
    capture: () => ({ pageId: 'p1', ...snapshot('译文') }),
    onDone: (before) => { if (before) store.push('p1', before); },
    reload: async () => undefined,
    notify: (kind, text) => notes.push(`${kind}:${text}`),
  });
  assert.deepEqual(notes, ['error:Error: 模型未就绪']);
  assert.equal(currentActivity(), null);
  assert.equal(store.undoDepth('p1'), 0);
});

test('界面忙碌时不启动单框任务', async () => {
  let ran = false;
  await runRegionJob('r1', 'external', async () => { ran = true; }, '完成', {
    blocked: true,
    setBusy: () => undefined,
    capture: () => null,
    onDone: () => undefined,
    reload: async () => undefined,
    notify: () => undefined,
  });
  assert.equal(ran, false);
  assert.equal(currentActivity(), null);
});

test('整卷级变更后只留当前页的历史', () => {
  const store = new PageHistoryStore();
  store.push('p1', snapshot('a'));
  store.push('p2', snapshot('b'));
  store.push('p1', snapshot('a2'), 'external');
  store.clearExcept('p1');
  assert.equal(store.pageCount(), 1);
  assert.equal(store.undoDepth('p1'), 2);
  assert.equal(store.undoDepth('p2'), 0);
  store.clearExcept(null);
  assert.equal(store.pageCount(), 0);
});

test('history_pages_are_capped：翻过 50 页后只保留最近使用的页，每页步数也有上限', () => {
  const store = new PageHistoryStore();
  for (let i = 0; i < 40; i++) store.push(`p${i}`, snapshot(`第 ${i} 页`));
  // 回到较早的页再改一笔：这一页重新成为最近使用
  store.push('p20', snapshot('回到第 20 页再改一笔'));
  for (let i = 40; i < 50; i++) store.push(`p${i}`, snapshot(`第 ${i} 页`));
  assert.equal(store.pageCount(), MAX_HISTORY_PAGES, '留有历史的页数不超过上限');
  assert.equal(store.undoDepth('p20'), 2, '回访过的页不该被挤掉');
  assert.equal(store.undoDepth('p21'), 0, '比它更久没动过的页被丢弃');
  assert.ok(store.undoDepth('p49') > 0, '最近翻过的页保留');

  for (let i = 0; i < MAX_HISTORY_STEPS + 10; i++) store.push('p49', snapshot(`第 ${i} 步`));
  assert.equal(store.undoDepth('p49'), MAX_HISTORY_STEPS, '单页的撤销步数不超过上限');
});

test('drain_keeps_failed_updates：第一条保存失败时第二条仍会提交，失败的那条留在队列里', async () => {
  const queue = new Map<string, string>([['a', 'A'], ['b', 'B']]);
  const tried: string[] = [];
  const failures = await drainQueue(queue, async (item) => {
    tried.push(item);
    if (item === 'A') throw new Error('版本冲突');
    return 'saved';
  });
  assert.deepEqual(tried, ['A', 'B'], '第一条失败不影响第二条提交');
  assert.deepEqual([...queue.keys()], ['a'], '失败的那条留在队列里等待重试');
  assert.equal(queue.get('a'), 'A');
  assert.equal(failures.length, 1);
  assert.equal(failures[0].item, 'A');
  assert.equal(String(failures[0].error), 'Error: 版本冲突');
});

test('drain_keeps_failed_updates：保存成功与已无处可写的条目都会出队', async () => {
  const queue = new Map<string, string>([['a', 'A'], ['b', 'B']]);
  const failures = await drainQueue(queue, async (item) => (item === 'A' ? 'saved' : 'skipped'));
  assert.deepEqual(failures, []);
  assert.equal(queue.size, 0);
});

test('排队期间被新草稿替换的条目不提交旧草稿，替换它的新草稿在同一次排空里接着提交', async () => {
  const queue = new Map<string, string>([['a', 'A'], ['b', 'B-旧']]);
  const submitted: string[] = [];
  await drainQueue(queue, async (item) => {
    submitted.push(item);
    if (item === 'A') queue.set('b', 'B-新');
    return 'saved';
  });
  assert.deepEqual(submitted, ['A', 'B-新'], '旧草稿不提交，替换它的新草稿紧接着提交');
  assert.equal(queue.size, 0, '排空结束后队列里不剩东西');
});

test('多选里含加锁气泡时判定为不可合并 / 删除', () => {
  const free = { id: 'free', translation_locked: false, inpaint_locked: false, region_locked: false };
  const translated = { id: 't', translation_locked: true, inpaint_locked: false, region_locked: false };
  const erased = { id: 'e', translation_locked: false, inpaint_locked: true, region_locked: false };
  const boxed = { id: 'b', translation_locked: false, inpaint_locked: false, region_locked: true };
  const regions = [free, translated, erased, boxed];
  assert.equal(selectionHasLockedRegion(regions, []), false);
  assert.equal(selectionHasLockedRegion(regions, ['free']), false);
  assert.equal(selectionHasLockedRegion(regions, ['free', 't']), true, '译文锁');
  assert.equal(selectionHasLockedRegion(regions, ['free', 'e']), true, '擦除锁');
  assert.equal(selectionHasLockedRegion(regions, ['free', 'b']), true, '框锁');
  // 不在所选范围内的加锁框不影响
  assert.equal(selectionHasLockedRegion(regions.filter((r) => r.id !== 't'), ['free']), false);
});

test('撤销基线过期的错误按固定标记识别，不再匹配中文文案', () => {
  const pageStale = '参数或状态校验失败: history_stale: 该页已由流水线更新，撤销历史已失效，请基于当前最新内容继续编辑';
  const regionsStale = '参数或状态校验失败: history_stale: 气泡或问题打点已变更，请刷新后重新编辑';
  assert.equal(isStaleHistoryError(pageStale), true);
  assert.equal(isStaleHistoryError(regionsStale), true);
  assert.equal(isStaleHistoryError(new Error(pageStale)), true);
  // 后端换了文案不影响判断；没有标记的错误不能被当成基线过期
  assert.equal(isStaleHistoryError('history_stale: 文案随便改'), true);
  assert.equal(isStaleHistoryError('参数或状态校验失败: 历史已失效'), false, '只有中文文案、没有标记');
  assert.equal(isStaleHistoryError('参数或状态校验失败: 快照含重复气泡 ID'), false);
  assert.equal(isStaleHistoryError(null), false);
  assert.equal(stripStaleHistoryPrefix(pageStale), '参数或状态校验失败: 该页已由流水线更新，撤销历史已失效，请基于当前最新内容继续编辑');
  assert.equal(stripStaleHistoryPrefix('参数或状态校验失败: 其他错误'), '参数或状态校验失败: 其他错误');
});

test('进度文字按固定间隔节流：密集事件只排一次更新，送达最新的一条', () => {
  let nextId = 0;
  const pending = new Map<number, () => void>();
  const delivered: string[] = [];
  const throttle = createMessageThrottle(
    (message) => delivered.push(message),
    100,
    (fn) => {
      const id = ++nextId;
      // 定时器触发后像真实定时器一样从队列里消失
      pending.set(id, () => { pending.delete(id); fn(); });
      return id;
    },
    (id) => { pending.delete(id); },
  );
  for (let i = 1; i <= 200; i++) throttle.push(`第 ${i} / 200 页`);
  assert.equal(pending.size, 1, '200 条事件只排一次更新');
  assert.equal(delivered.length, 0, '间隔未到不更新');
  [...pending.values()][0]();
  assert.deepEqual(delivered, ['第 200 / 200 页'], '只送达最新的一条');
  assert.equal(pending.size, 0);

  // 结束事件立即送达，并取消还没到点的那一条
  throttle.push('第 1 / 200 页');
  throttle.pushNow('翻译完成');
  assert.equal(pending.size, 0);
  assert.deepEqual(delivered, ['第 200 / 200 页', '翻译完成']);

  // 销毁后不再送达
  throttle.push('不会送达');
  throttle.dispose();
  assert.equal(pending.size, 0);
});
