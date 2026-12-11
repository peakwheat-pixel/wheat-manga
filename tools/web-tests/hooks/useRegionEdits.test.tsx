// 气泡修改排队保存 hook 的回归测试（vitest + jsdom + @testing-library/react）。
// 这里验证 useRegionEdits 的 React 粘合层：队列 ref 的存取、保存成功与失败后的状态、修改入口的守卫。
// 队列逐条提交的规则（drainQueue）由 workbenchHistory.test.ts 覆盖，不在这里重复。
// 撤销、键盘与外部变更的历史见 useRegionEdits.undo.test.tsx：同一个 hook 的测试因 300 行上限按职责分成两个文件，夹具保持一致。
// Tauri IPC 全部替换为 mock：测试环境里没有 Tauri，真实的 invoke 不会被执行到
import { act, cleanup, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn<(cmd: string, args?: Record<string, unknown>) => Promise<unknown>>(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import type { PageItem, RegionItem } from '../../../src/lib/types.ts';
import { RegionInspector } from '../../../src/components/workbench/RegionInspector.tsx';
import { usePageHistory } from '../../../src/components/workbench/usePageHistory.ts';
import { useRegionEdits } from '../../../src/components/workbench/useRegionEdits.ts';
import { currentActivity, setActivity, useActivity } from '../../../src/lib/workbenchActivity.ts';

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

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => { resolve = res; });
  return { promise, resolve };
}
/** 提交一条气泡修改并等保存流程结束 */
const update = (ui: Setup, draft: RegionItem) =>
  act(async () => { await ui.result.current.edits.handleUpdateRegion(draft); });
const commands = () => invokeMock.mock.calls.map(([cmd]) => cmd);
const lastCall = () => invokeMock.mock.calls.at(-1) as [string, Record<string, unknown>];
const savedTexts = () => invokeMock.mock.calls.map(([, args]) => (args?.input as RegionItem).translated_text);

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

it.each([false, true])('保存译文时连点竖排和居中，最终写入三项修改（提前失焦：%s）', async (blurBeforeClick) => {
  const initial = makeRegion('r1', '旧译文', { text_align: 'start' });
  const gate = deferred<RegionItem>();
  const noop = () => {};
  invokeMock.mockImplementationOnce(() => gate.promise).mockImplementation(async (_cmd, args) => ({
    ...(args?.input as RegionItem), updated_at: 'v3',
  }));
  function Harness() {
    const [regions, setRegions] = useState([initial]);
    const activity = useActivity();
    const history = usePageHistory();
    const edits = useRegionEdits({
      page, regions, history, ready: true, issues: [], selected: ['r1'], publish: (_pageId, rows) => setRegions(rows),
      refreshIssues: async () => {}, reload: async () => {}, select: noop, setToolMode: noop,
      inspect: noop, escape: noop, notify: noop,
    });
    return <RegionInspector activeBook={null} hasActivePage regions={regions} selectedIds={['r1']} fonts={[]}
      settingsMap={{}} pageLocked={false} running={activity !== null} busyRegionId={null} onUpdateRegion={edits.handleUpdateRegion}
      canQueueLayout={activity === 'saving' && edits.savingRegionEdits}
      onLivePreviewChange={noop} onApplyStyleToPage={noop} onSmartBreak={noop} onStripBreaks={noop}
      onReInpaint={noop} onRetranslate={noop} onMergeSelected={noop} onDeleteSelected={noop} onUpdateSetting={noop}
      onChangeFontSizeOffset={noop} onResetFontSizeOffset={noop} onChangeBoxPaddingPx={noop} onResetBoxPaddingPx={noop}
      onApplyTypesetToAll={noop} />;
  }
  render(<Harness />);
  const translation = screen.getByPlaceholderText(/Ctrl\+Enter/);
  const vertical = screen.getByRole<HTMLButtonElement>('button', { name: '竖排' });
  const center = screen.getByTitle<HTMLButtonElement>('居中');
  act(() => setActivity('saving'));
  expect(vertical.disabled).toBe(true);
  expect(center.disabled).toBe(true);
  act(() => setActivity(null));
  fireEvent.change(translation, { target: { value: '新译文' } });
  if (blurBeforeClick) fireEvent.blur(translation);
  expect(vertical.disabled).toBe(false);
  fireEvent.click(vertical);
  expect(center.disabled).toBe(false);
  fireEvent.click(center);
  expect(savedTexts()).toEqual(['新译文']);

  const first = lastCall()[1].input as RegionItem;
  await act(async () => { gate.resolve({ ...first, updated_at: 'v2' }); });
  expect(savedTexts()).toEqual(['新译文', '新译文']);
  expect(lastCall()[1].input).toMatchObject({ writing_mode: 'vertical', text_align: 'center', updated_at: 'v2' });
  expect((translation as HTMLTextAreaElement).value).toBe('新译文');
});

it('一次修改保存为一条 update_region：版本号取气泡列表里的最新值，留空的对齐与擦除模式补默认值，成功后发布并记一步可撤销的历史', async () => {
  const ui = setup();
  const saved = makeRegion('r1', '人工修改', { updated_at: 'v2' });
  invokeMock.mockResolvedValueOnce(saved);
  await update(ui, makeRegion('r1', '人工修改', { updated_at: '草稿里的旧版本', text_align: '', inpaint_mode: '' }));
  expect(commands()).toEqual(['update_region']);
  expect(lastCall()[1].input).toMatchObject({
    id: 'r1', translated_text: '人工修改', updated_at: 'v1', text_align: 'center', inpaint_mode: 'lama',
  });
  expect(ui.publish).toHaveBeenCalledTimes(1);
  expect(ui.publish.mock.calls[0][1].map((r) => [r.id, r.translated_text, r.updated_at]))
    .toEqual([['r1', '人工修改', 'v2'], ['r2', '机器译文二', 'v1']]);
  const { history } = ui.result.current;
  expect(history.peekUndoKind('p1')).toBe('edit');
  expect(textsOf(history.peekUndo('p1')?.regions ?? [])).toEqual(['机器译文一', '机器译文二']);
  // 普通修改不刷新问题打点，成功时也不提示
  expect(ui.refreshIssues).not.toHaveBeenCalled();
  expect(ui.notify).not.toHaveBeenCalled();
  expect(currentActivity()).toBe(null);
});

it('保存失败的那条留在队列里，下一次修改时先重试它，再提交新的修改', async () => {
  const ui = setup();
  const conflict = '参数或状态校验失败: 气泡或问题打点已变更，请刷新后重新编辑';
  invokeMock.mockRejectedValueOnce(conflict);
  await update(ui, makeRegion('r1', '第一次的修改'));
  expect(commands()).toEqual(['update_region']);
  expect(ui.publish).not.toHaveBeenCalled();
  expect(ui.result.current.history.canUndo('p1')).toBe(false);
  expect(ui.notify).toHaveBeenCalledWith('error', `气泡 #1「原文r1」保存失败（${conflict}）。未保存的修改已保留，下次编辑时会重试`);
  expect(currentActivity()).toBe(null);

  const retried = makeRegion('r1', '第一次的修改', { updated_at: 'v2' });
  const second = makeRegion('r2', '另一个气泡的修改', { updated_at: 'v2' });
  invokeMock.mockResolvedValueOnce(retried).mockResolvedValueOnce(second);
  await update(ui, second);
  expect(savedTexts()).toEqual(['第一次的修改', '第一次的修改', '另一个气泡的修改']);
  expect(ui.notify).toHaveBeenCalledTimes(1);
  // 两次成功的保存各记一步；最近一步是保存第二个气泡之前的样子，那时第一个气泡已是重试成功后的内容
  expect(textsOf(ui.result.current.history.peekUndo('p1')?.regions ?? [])).toEqual(['第一次的修改', '机器译文二']);
});

it('同一个气泡再次修改时，队列里失败的那条被最新草稿替换，重试只提交最新内容', async () => {
  const ui = setup();
  invokeMock.mockRejectedValueOnce('写入失败');
  await update(ui, makeRegion('r1', '旧草稿'));
  invokeMock.mockResolvedValueOnce(makeRegion('r1', '新草稿', { updated_at: 'v2' }));
  await update(ui, makeRegion('r1', '新草稿'));
  expect(savedTexts()).toEqual(['旧草稿', '新草稿']);
  expect(ui.notify).toHaveBeenCalledTimes(1);
});

it('保存还没返回时到达的修改不会并发发出：等前一条写完后紧接着提交，不用等下一次编辑', async () => {
  const ui = setup();
  const gate = deferred<RegionItem>();
  invokeMock.mockImplementationOnce(() => gate.promise);
  let queued!: Promise<void>;
  act(() => {
    void ui.result.current.edits.handleUpdateRegion(makeRegion('r1', '第一个修改'));
    queued = ui.result.current.edits.handleUpdateRegion(makeRegion('r2', '排队中的修改'));
  });
  expect(commands(), '前一条还没返回时不并发发出第二条').toEqual(['update_region']);
  expect(currentActivity()).toBe('saving');
  const saved = (text: string) => makeRegion('r1', text, { updated_at: 'v2' });
  invokeMock.mockResolvedValueOnce(makeRegion('r2', '排队中的修改', { updated_at: 'v2' }));
  await act(async () => { gate.resolve(saved('第一个修改')); await queued; });
  // 排队的修改紧接着就提交了。它若留在队列里等下一次编辑，用户在这期间翻页或关掉工作台，这次修改就没了
  expect(savedTexts()).toEqual(['第一个修改', '排队中的修改']);
  expect(currentActivity()).toBe(null);
  expect(ui.notify).not.toHaveBeenCalled();
});

it('页面未就绪或已锁定时修改被忽略，不发起保存', async () => {
  const ui = setup();
  ui.setProps({ ready: false });
  await update(ui, makeRegion('r1', 'x'));
  ui.setProps({ ready: true, page: { ...page, page_locked: true } });
  await update(ui, makeRegion('r1', 'x'));
  expect(invokeMock).not.toHaveBeenCalled();
  expect(ui.notify).not.toHaveBeenCalled();
});

it('其他任务占着界面时到达的修改被拒绝并提示，不排队', async () => {
  const ui = setup();
  const gate = deferred<RegionItem[]>();
  invokeMock.mockImplementationOnce(() => gate.promise);
  let deleting!: Promise<void>;
  act(() => { deleting = ui.result.current.edits.handleDeleteRegions(['r2']); });
  expect(commands()).toEqual(['delete_regions']);
  // 删除还在保存：属性面板的修改不能挤进来
  await update(ui, makeRegion('r1', 'x'));
  expect(ui.notify).toHaveBeenLastCalledWith('info', '正在保存上一步修改，请稍后重试');
  expect(commands()).toEqual(['delete_regions']);
  gate.resolve([makeRegion('r1', '机器译文一')]);
  await act(async () => { await deleting; });
  setActivity('pipeline');
  await update(ui, makeRegion('r1', 'x'));
  expect(ui.notify).toHaveBeenLastCalledWith('info', '当前正在处理流水线或单框任务，请稍后重试');
  expect(commands()).toEqual(['delete_regions']);
});
