// 页面级撤销栈 hook 的回归测试（vitest + jsdom + @testing-library/react）。
// 这里验证 usePageHistory 的 React 粘合层：栈在多次渲染之间的存续、订阅如何驱动重渲染、返回接口的稳定性、参数的透传。
// 栈本身（出栈入栈、容量上限的判定）由 workbenchHistory.test.ts 直接测 PageHistoryStore 覆盖
import { act, cleanup, renderHook } from '@testing-library/react';
import type { Mock } from 'vitest';
import { afterEach, expect, it, vi } from 'vitest';

import type { RegionItem } from '../../../src/lib/types.ts';
import {
  MAX_HISTORY_PAGES,
  MAX_HISTORY_STEPS,
  PageHistoryStore,
  type Snapshot,
} from '../../../src/components/workbench/pageHistoryStore.ts';
import { usePageHistory } from '../../../src/components/workbench/usePageHistory.ts';

const region = (id: string, text: string) => ({ id, translated_text: text } as RegionItem);
const snapshot = (...texts: string[]): Snapshot => ({
  regions: texts.map((text, i) => region(`r${i + 1}`, text)),
  links: [],
});
const textsOf = (value: Snapshot | null) => (value?.regions ?? []).map((r) => r.translated_text);

/** 挂载 hook，并记下每次渲染期间读到的「这一页是否可撤销」（与 useWorkbenchState 里 canUndo 的取法一致） */
function setup(pageId = 'p1') {
  const seen: boolean[] = [];
  const rendered = renderHook(() => {
    const history = usePageHistory();
    seen.push(history.canUndo(pageId));
    return history;
  });
  return { ...rendered, seen };
}

afterEach(() => {
  // 没有开启 vitest globals，Testing Library 不会自动卸载用例里挂载的 hook，这里显式清理
  cleanup();
  vi.restoreAllMocks();
});

it('修改入栈后该页可以撤销；撤销提交后可以重做', () => {
  const ui = setup();
  expect(ui.result.current.canUndo('p1')).toBe(false);
  // 入栈时留存的是快照的副本，之后改动传入的对象不影响可撤销的内容
  const before = snapshot('修改前');
  act(() => { ui.result.current.pushHistory('p1', before); });
  before.regions[0].translated_text = '入栈后被外部改动';
  // 入栈会触发重渲染：像 useWorkbenchState 那样，从最新一次渲染的结果读取
  const history = ui.result.current;
  expect(history.canUndo('p1')).toBe(true);
  expect(history.canRedo('p1')).toBe(false);
  expect(history.peekUndoKind('p1')).toBe('edit');
  expect(textsOf(history.peekUndo('p1'))).toEqual(['修改前']);
  act(() => { history.commitUndo('p1', snapshot('修改后')); });
  expect(history.canUndo('p1')).toBe(false);
  expect(history.canRedo('p1')).toBe(true);
  expect(textsOf(history.peekRedo('p1'))).toEqual(['修改后']);
  act(() => { history.commitRedo('p1', snapshot('回到修改前')); });
  expect(history.canUndo('p1')).toBe(true);
  expect(history.canRedo('p1')).toBe(false);
  expect(textsOf(history.peekUndo('p1'))).toEqual(['回到修改前']);
});

it('历史每变化一次就重渲染一次，渲染期间读到的可撤销状态是最新的', () => {
  const ui = setup();
  expect(ui.seen).toEqual([false]);
  act(() => { ui.result.current.pushHistory('p1', snapshot('修改前')); });
  act(() => { ui.result.current.commitUndo('p1', snapshot('修改后')); });
  act(() => { ui.result.current.pushHistory('p1', snapshot('再次修改前')); });
  act(() => { ui.result.current.clearHistory('p1'); });
  expect(ui.seen).toEqual([false, true, false, true, false]);
  // 清空一页本来就没有历史的页：没有变化，不该触发渲染
  act(() => { ui.result.current.clearHistory('p9'); });
  act(() => { ui.result.current.clearAll(); });
  expect(ui.seen).toHaveLength(5);
});

it('整卷级变更后清栈：只保留指定页的历史，其余页不可撤销', () => {
  const history = setup('p2').result.current;
  act(() => {
    history.pushHistory('p1', snapshot('第一页的修改'));
    history.pushHistory('p2', snapshot('第二页的修改'));
    history.pushHistory('p3', snapshot('第三页的修改'));
  });
  const undoable = () => [history.canUndo('p1'), history.canUndo('p2'), history.canUndo('p3')];
  expect(undoable()).toEqual([true, true, true]);
  act(() => { history.clearExcept('p2'); });
  expect(undoable()).toEqual([false, true, false]);
  expect(textsOf(history.peekUndo('p2'))).toEqual(['第二页的修改']);
  // 不保留任何页：全部作废
  act(() => { history.clearExcept(null); });
  expect(undoable()).toEqual([false, false, false]);
  act(() => { history.pushHistory('p1', snapshot('流水线之前的修改')); });
  act(() => { history.clearAll(); });
  expect(history.canUndo('p1')).toBe(false);
});

it('各页的历史互相隔离，清空其中一页不影响其他页', () => {
  const history = setup().result.current;
  act(() => {
    history.pushHistory('p1', snapshot('第一页的修改'));
    history.pushHistory('p2', snapshot('第二页的修改'));
  });
  act(() => { history.clearHistory('p1'); });
  expect([history.canUndo('p1'), history.canUndo('p2')]).toEqual([false, true]);
  // 没有当前页时不可撤销也不可重做
  expect(history.canUndo(null)).toBe(false);
  expect(history.canRedo(null)).toBe(false);
});

it('没有指明类型时记为普通精修，external 与 pixels 原样记录', () => {
  const history = setup().result.current;
  act(() => {
    history.pushHistory('p1', snapshot('精修之前'));
    history.pushHistory('p1', snapshot('单框重译之前'), 'external');
    history.pushHistory('p1', snapshot('重擦之前'), 'pixels');
  });
  expect(history.peekUndoKind('p1')).toBe('pixels');
  act(() => { history.commitUndo('p1', snapshot('现在')); });
  expect(history.peekUndoKind('p1')).toBe('external');
  act(() => { history.commitUndo('p1', snapshot('现在')); });
  expect(history.peekUndoKind('p1')).toBe('edit');
});

it('返回的对象与方法在重渲染与历史变化之间保持同一引用，栈也不会因为重渲染而丢失', () => {
  const ui = setup();
  const history = ui.result.current;
  act(() => { history.pushHistory('p1', snapshot('修改前')); });
  ui.rerender();
  expect(ui.seen).toHaveLength(3);
  expect(ui.result.current).toBe(history);
  expect(ui.result.current.pushHistory).toBe(history.pushHistory);
  expect(ui.result.current.canUndo).toBe(history.canUndo);
  expect(history.canUndo('p1')).toBe(true);
});

it('卸载时取消对栈的订阅', () => {
  const unsubscribers: Array<Mock<() => void>> = [];
  const original = PageHistoryStore.prototype.subscribe;
  vi.spyOn(PageHistoryStore.prototype, 'subscribe').mockImplementation(function (this: PageHistoryStore, listener) {
    const unsubscribe = vi.fn(original.call(this, listener));
    unsubscribers.push(unsubscribe);
    return unsubscribe;
  });
  const ui = setup();
  expect(unsubscribers).toHaveLength(1);
  ui.unmount();
  expect(unsubscribers[0]).toHaveBeenCalledTimes(1);
});

it('容量上限：单页只保留最近 50 步，更早的步数被丢弃', () => {
  const history = setup().result.current;
  act(() => {
    for (let step = 1; step <= MAX_HISTORY_STEPS + 10; step += 1) history.pushHistory('p1', snapshot(`第 ${step} 步之前`));
  });
  expect(history.canUndo('p1')).toBe(true);
  expect(textsOf(history.peekUndo('p1'))).toEqual([`第 ${MAX_HISTORY_STEPS + 10} 步之前`]);
  // 一路撤销到头：最早还能撤销的是第 11 步之前
  act(() => {
    for (let i = 1; i < MAX_HISTORY_STEPS; i += 1) history.commitUndo('p1', snapshot('现在'));
  });
  expect(textsOf(history.peekUndo('p1'))).toEqual(['第 11 步之前']);
  act(() => { history.commitUndo('p1', snapshot('现在')); });
  expect(history.canUndo('p1')).toBe(false);
  expect(history.canRedo('p1')).toBe(true);
});

it('容量上限：留有历史的页数不超过 20 页，最久没动过的页先被丢弃', () => {
  const history = setup().result.current;
  act(() => {
    for (let i = 0; i <= MAX_HISTORY_PAGES; i += 1) history.pushHistory(`p${i}`, snapshot(`第 ${i} 页的修改`));
  });
  // 21 页超过上限：最早入栈的 p0 被丢弃
  expect([history.canUndo('p0'), history.canUndo('p1'), history.canUndo(`p${MAX_HISTORY_PAGES}`)]).toEqual([false, true, true]);
});

it('每个 hook 实例各有一份历史栈，互不影响', () => {
  const { result } = renderHook(() => ({ first: usePageHistory(), second: usePageHistory() }));
  act(() => { result.current.first.pushHistory('p1', snapshot('第一个面板的修改')); });
  expect(result.current.first.canUndo('p1')).toBe(true);
  expect(result.current.second.canUndo('p1')).toBe(false);
  act(() => { result.current.second.clearAll(); });
  expect(result.current.first.canUndo('p1')).toBe(true);
});
