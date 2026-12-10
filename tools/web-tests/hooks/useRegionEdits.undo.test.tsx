// 气泡修改 hook 的撤销、键盘与外部变更历史的回归测试（vitest + jsdom + @testing-library/react）。
// 这里验证 useRegionEdits 的 React 粘合层：撤销出错时的分支、写入成功才出栈、键盘监听的接线、外部变更前的快照入栈。
// 过期错误的识别（historyErrors）与栈本身（PageHistoryStore）由 workbenchHistory.test.ts 覆盖，不在这里重复。
// 排队保存见 useRegionEdits.test.tsx：同一个 hook 的测试因 300 行上限按职责分成两个文件，夹具保持一致。
// Tauri IPC 全部替换为 mock：测试环境里没有 Tauri，真实的 invoke 不会被执行到
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import type { IssueMarkerItem, PageItem, RegionItem } from '../../../src/lib/types.ts';
import { STALE_HISTORY_PREFIX } from '../../../src/components/workbench/historyErrors.ts';
import { usePageHistory } from '../../../src/components/workbench/usePageHistory.ts';
import { useRegionEdits } from '../../../src/components/workbench/useRegionEdits.ts';
import { currentActivity, setActivity } from '../../../src/lib/workbenchActivity.ts';

type Args = Parameters<typeof useRegionEdits>[0];

function makeRegion(id: string, translated_text: string, overrides: Partial<RegionItem> = {}): RegionItem {
  return {
    id, page_id: 'p1', sort_order: 0, panel_index: null,
    bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.1, polygon_json: null,
    in_bubble: true, is_sfx: false, source_text: `原文${id}`, translated_text,
    font_family: null, font_size: null, writing_mode: 'horizontal', text_color: '#000000', stroke_color: null,
    bg_color: null, stroke_width: 0, rotation: 0, line_height: 1.25, letter_spacing: 0,
    text_align: 'center', style_json: '', inpaint_mode: 'lama',
    translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false, updated_at: 'v1',
    ...overrides,
  };
}
const initialRegions = () => [makeRegion('r1', '机器译文一'), makeRegion('r2', '机器译文二')];
const textsOf = (rows: RegionItem[]) => rows.map((r) => r.translated_text);
const page: PageItem = {
  id: 'p1', book_id: 'b1', chapter_id: null, page_index: 0, rel_path: 'p001.png',
  width: 1000, height: 1400, is_webtoon_strip: false, status: 'done', translate_status: 'done', inpaint_status: 'done',
  error_stage: null, error_message: null, page_locked: false, is_trashed: false, clean_image_path: null, updated_at: 'pv1',
};
const marker = (id: string, region_id: string | null, page_id = 'p1'): IssueMarkerItem => ({
  id, book_id: 'b1', page_id, region_id, pos_x: null, pos_y: null, kind: 'translation', note: '', state: 'open', created_at: 'c1', resolved_at: null,
});

/** 与 useWorkbenchState 相同的接线：撤销历史与气泡编辑两个 hook 一起挂载 */
function setup(overrides: Partial<Omit<Args, 'history'>> = {}) {
  const callbacks = {
    select: vi.fn<(ids: string[]) => void>(),
    publish: vi.fn<(pageId: string, rows: RegionItem[]) => void>(),
    refreshIssues: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    reload: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    setToolMode: vi.fn(),
    inspect: vi.fn(),
    escape: vi.fn(),
    notify: vi.fn<(kind: 'info' | 'error', text: string) => void>(),
  };
  let current: Omit<Args, 'history'> = { page, ready: true, regions: initialRegions(), issues: [], selected: [], ...overrides, ...callbacks };
  const rendered = renderHook((p: Omit<Args, 'history'>) => {
    const history = usePageHistory();
    return { history, edits: useRegionEdits({ ...p, history }) };
  }, { initialProps: current });
  /** 像父组件那样更新传给 hook 的属性：在现有属性的基础上改动，而不是退回初始属性 */
  const setProps = (next: Partial<Omit<Args, 'history'>>) => {
    current = { ...current, ...next };
    rendered.rerender(current);
  };
  return { ...rendered, props: current, setProps, ...callbacks };
}
type Setup = ReturnType<typeof setup>;

/** 像父组件那样：保存一次修改并入栈，再把发布出来的气泡列表回传给 hook */
async function withSavedEdit() {
  const ui = setup();
  const saved = makeRegion('r1', '人工修改', { updated_at: 'v2' });
  invokeMock.mockResolvedValueOnce(saved);
  await act(async () => { await ui.result.current.edits.handleUpdateRegion(makeRegion('r1', '人工修改')); });
  ui.setProps({ regions: [saved, ...ui.props.regions.slice(1)] });
  return ui;
}

const commands = () => invokeMock.mock.calls.map(([cmd]) => cmd);
const lastCall = () => invokeMock.mock.calls.at(-1) as [string, Record<string, unknown>];
const undo = (ui: Setup, dir: 'undo' | 'redo' = 'undo') =>
  act(async () => { await ui.result.current.edits.handleUndoRedo(dir); });
/** 像真实按键那样从元素上派发并冒泡到 window */
const pressKey = (target: Element, init: KeyboardEventInit) => act(async () => {
  target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));
});

beforeEach(() => {
  invokeMock.mockReset();
  // 没有为某条 command 安排返回值：说明用例发出了不该有的 IPC，直接失败
  invokeMock.mockImplementation((cmd) => { throw new Error(`测试没有为 Tauri command 安排返回值：${cmd}`); });
});
afterEach(() => {
  // 没有开启 vitest globals，Testing Library 不会自动卸载用例里挂载的 hook，这里显式清理
  cleanup();
  // 活动状态是模块级的单例：用例中途失败时可能停在「保存中」，复位以免影响后面的用例
  setActivity(null);
});

it('撤销把栈顶的气泡内容写回，成功后才出栈并变为可重做', async () => {
  const ui = await withSavedEdit();
  const afterSave = ui.publish.mock.calls[0][1];
  const restored = initialRegions();
  invokeMock.mockResolvedValueOnce(restored);
  await undo(ui);
  expect(lastCall()).toEqual(['sync_page_regions_snapshot', {
    pageId: 'p1', expectedPageUpdatedAt: 'pv1', regions: restored, expectedRegions: afterSave, issueLinks: [], expectedIssueLinks: [],
  }]);
  const { history } = ui.result.current;
  expect([history.canUndo('p1'), history.canRedo('p1')]).toEqual([false, true]);
  expect(ui.publish).toHaveBeenLastCalledWith('p1', restored);
  expect(ui.refreshIssues).toHaveBeenCalledTimes(1);
  expect(ui.notify).toHaveBeenLastCalledWith('info', '已撤销');
  invokeMock.mockResolvedValueOnce(afterSave);
  await undo(ui, 'redo');
  expect([history.canUndo('p1'), history.canRedo('p1')]).toEqual([true, false]);
  expect(ui.notify).toHaveBeenLastCalledWith('info', '已重做');
});

it('撤销时问题打点恢复到快照当时的关联气泡', async () => {
  const ui = setup({ issues: [marker('m1', 'r1')] });
  act(() => {
    ui.result.current.history.pushHistory('p1', { regions: initialRegions(), links: [{ id: 'm1', region_id: 'r2' }] });
  });
  invokeMock.mockResolvedValueOnce(initialRegions());
  await undo(ui);
  expect(lastCall()[1]).toMatchObject({ issueLinks: [{ id: 'm1', region_id: 'r2' }], expectedIssueLinks: [{ id: 'm1', region_id: 'r1' }] });
});

it('撤销遇到「历史已失效」错误：放弃这一页的撤销历史并重新加载', async () => {
  const ui = await withSavedEdit();
  const detail = '该页已由流水线更新，撤销历史已失效，请基于当前最新内容继续编辑';
  invokeMock.mockRejectedValueOnce(`参数或状态校验失败: ${STALE_HISTORY_PREFIX}${detail}`);
  await undo(ui);
  expect(ui.result.current.history.canUndo('p1')).toBe(false);
  expect(ui.reload).toHaveBeenCalledTimes(1);
  expect(ui.publish).toHaveBeenCalledTimes(1);
  expect(ui.notify).toHaveBeenCalledWith('error', `参数或状态校验失败: ${detail}`);
  expect(currentActivity()).toBe(null);
});

it('撤销遇到其他错误：历史保留，不重新加载', async () => {
  const ui = await withSavedEdit();
  const before = textsOf(ui.result.current.history.peekUndo('p1')?.regions ?? []);
  invokeMock.mockRejectedValueOnce('参数或状态校验失败: 快照含重复气泡 ID');
  await undo(ui);
  expect(ui.result.current.history.canUndo('p1')).toBe(true);
  expect(textsOf(ui.result.current.history.peekUndo('p1')?.regions ?? [])).toEqual(before);
  expect(ui.reload).not.toHaveBeenCalled();
  expect(ui.refreshIssues).not.toHaveBeenCalled();
  expect(ui.notify).toHaveBeenCalledWith('error', '参数或状态校验失败: 快照含重复气泡 ID');
});

it('栈顶是底图操作时撤销只出栈并提示，不写回气泡', async () => {
  const ui = setup();
  const { history } = ui.result.current;
  const step = () => ({ regions: initialRegions(), links: [] });
  act(() => { history.pushHistory('p1', step(), 'edit'); history.pushHistory('p1', step(), 'pixels'); });
  await undo(ui);
  expect(invokeMock).not.toHaveBeenCalled();
  expect(ui.notify).toHaveBeenCalledWith('info', '底图的修改不可撤销，已跳过这一步；可以继续撤销更早的文本与样式修改');
  expect(history.peekUndoKind('p1')).toBe('edit');
  expect(history.canRedo('p1')).toBe(true);
  // 没有可撤销的步骤时什么都不做
  act(() => { history.clearAll(); });
  await undo(ui);
  expect(ui.notify).toHaveBeenCalledTimes(1);
});

it('键盘：画布上的 Ctrl+Z 撤销、Delete 删除所选、Escape 交给转义回调', async () => {
  const ui = await withSavedEdit();
  invokeMock.mockResolvedValueOnce(initialRegions());
  await pressKey(document.body, { key: 'z', ctrlKey: true });
  expect(commands()).toEqual(['update_region', 'sync_page_regions_snapshot']);
  ui.setProps({ selected: ['r2'] });
  invokeMock.mockResolvedValueOnce([makeRegion('r1', '人工修改', { updated_at: 'v2' })]);
  await pressKey(document.body, { key: 'Delete' });
  expect(commands()).toEqual(['update_region', 'sync_page_regions_snapshot', 'delete_regions']);
  expect(ui.select).toHaveBeenLastCalledWith([]);
  await pressKey(document.body, { key: 'Escape' });
  expect(ui.escape).toHaveBeenCalledTimes(1);
});

it('焦点在输入框里或有对话框打开时，工作台快捷键不生效', async () => {
  const ui = setup({ selected: ['r2'] });
  const textarea = document.createElement('textarea');
  document.body.append(textarea);
  await pressKey(textarea, { key: 'Delete' });
  textarea.remove();
  const dialog = document.createElement('dialog');
  dialog.setAttribute('open', '');
  document.body.append(dialog);
  await pressKey(document.body, { key: 'z', ctrlKey: true });
  await pressKey(document.body, { key: 'Escape' });
  dialog.remove();
  expect(invokeMock).not.toHaveBeenCalled();
  expect(ui.escape).not.toHaveBeenCalled();
});

it('卸载后不再响应工作台快捷键', async () => {
  const ui = setup({ selected: ['r2'] });
  ui.unmount();
  await pressKey(document.body, { key: 'Delete' });
  expect(invokeMock).not.toHaveBeenCalled();
});

it('外部变更前的页面快照只含当前页的问题打点；变更后入栈，页面已切走则不入栈', () => {
  const ui = setup({ issues: [marker('m1', 'r1'), marker('m2', 'r9', 'p2')] });
  const { history, edits } = ui.result.current;
  const before = edits.capturePageSnapshot();
  expect(before).toEqual({ pageId: 'p1', regions: ui.props.regions, links: [{ id: 'm1', region_id: 'r1' }] });
  act(() => { edits.pushExternalHistory(before, 'external'); });
  expect(history.peekUndoKind('p1')).toBe('external');
  ui.setProps({ page: { ...page, id: 'p2' } });
  act(() => { ui.result.current.edits.pushExternalHistory(before, 'external'); });
  expect(history.canUndo('p2')).toBe(false);
  ui.setProps({ page: null });
  expect(ui.result.current.edits.capturePageSnapshot()).toBeNull();
});

it('整卷级变更结束后：当前页变更前的样子入栈，其他页的撤销历史作废', () => {
  const ui = setup();
  const { history, edits } = ui.result.current;
  const before = edits.capturePageSnapshot();
  const step = { regions: initialRegions(), links: [] };
  act(() => { history.pushHistory('p1', step); history.pushHistory('p9', step); });
  act(() => { edits.finishBookWideChange(before); });
  expect([history.canUndo('p1'), history.canUndo('p9')]).toEqual([true, false]);
  expect(history.peekUndoKind('p1')).toBe('external');
});
