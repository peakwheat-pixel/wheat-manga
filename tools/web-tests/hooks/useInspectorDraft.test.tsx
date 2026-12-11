// 精修属性面板草稿 hook 的回归测试（vitest + jsdom + @testing-library/react）。
// 这里验证 useInspectorDraft 的 React 粘合层：state 与 ref 的变化、effect 的执行时机、回调收到什么。
// 防抖调度器、数值钳制这些不依赖界面框架的逻辑由 workbenchDraftInput.test.ts 覆盖，不在这里重复
import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { RegionItem } from '../../../src/lib/types.ts';
import { useInspectorDraft } from '../../../src/components/workbench/useInspectorDraft.ts';

type Options = Parameters<typeof useInspectorDraft>[0];

function makeRegion(overrides: Partial<RegionItem> = {}): RegionItem {
  return {
    id: 'r1', page_id: 'p1', sort_order: 0, panel_index: null,
    bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.1, polygon_json: null,
    in_bubble: true, is_sfx: false, source_text: '原文', translated_text: '机器译文',
    font_family: null, font_size: null, writing_mode: 'horizontal', text_color: '#000000', stroke_color: null,
    bg_color: null, stroke_width: 0, rotation: 0, line_height: 1.25, letter_spacing: 0,
    text_align: 'center', style_json: '', inpaint_mode: 'lama',
    translation_locked: false, inpaint_locked: false, region_locked: false, manual_edited: false, updated_at: 'v1',
    ...overrides,
  };
}

function setup(overrides: Partial<Omit<Options, 'onUpdateRegion' | 'onLivePreviewChange'>> = {}) {
  const onUpdateRegion = vi.fn<Options['onUpdateRegion']>();
  const onLivePreviewChange = vi.fn<Options['onLivePreviewChange']>();
  const options: Options = { region: makeRegion(), ...overrides, onUpdateRegion, onLivePreviewChange };
  return { ...renderHook((props: Options) => useInspectorDraft(props), { initialProps: options }), options, onUpdateRegion, onLivePreviewChange };
}
type Setup = ReturnType<typeof setup>;

/** 模拟在译文输入框里打字 */
const typeTranslation = (ui: Setup, text: string) => act(() => { ui.result.current.updateTranslation(text); });
/** 推进虚拟时间，并把期间触发的异步提交跑完 */
const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
/** 依次保存过的译文 */
const savedTexts = (onUpdateRegion: Setup['onUpdateRegion']) => onUpdateRegion.mock.calls.map(([region]) => region.translated_text);
/** 实时预览回调依次收到的译文（null 表示清空预览） */
const previewTexts = (onLivePreviewChange: Setup['onLivePreviewChange']) =>
  onLivePreviewChange.mock.calls.map(([region]) => region?.translated_text ?? null);

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => { resolve = res; });
  return { promise, resolve };
}

beforeEach(() => {
  // 只接管定时器：hook 的 400ms 防抖用的是 window.setTimeout
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] });
});
afterEach(() => {
  // 没有开启 vitest globals，Testing Library 不会自动卸载用例里挂载的 hook，这里显式清理
  cleanup();
  vi.useRealTimers();
});

it('普通输入：草稿与实时预览即时更新，停止输入一个防抖间隔后只提交一次最新值', async () => {
  const ui = setup();
  typeTranslation(ui, '你');
  typeTranslation(ui, '你好');
  typeTranslation(ui, '你好，世界');
  expect(ui.result.current.draftTr).toBe('你好，世界');
  // 进入面板时先清一次预览，之后每次输入都立刻送出最新的气泡
  expect(previewTexts(ui.onLivePreviewChange)).toEqual([null, '你', '你好', '你好，世界']);
  await advance(399);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  await advance(1);
  expect(ui.onUpdateRegion).toHaveBeenCalledTimes(1);
  expect(ui.onUpdateRegion).toHaveBeenCalledWith(expect.objectContaining({
    id: 'r1', translated_text: '你好，世界', source_text: '原文', manual_edited: true,
  }), expect.any(Function));
  // 提交完成后清掉实时预览，画布回到数据库里的那一份
  expect(previewTexts(ui.onLivePreviewChange).at(-1)).toBe(null);
});

it('失焦 flush 立即提交并取消待发的防抖提交，之后再 flush 或到点都不会重复保存', async () => {
  const ui = setup();
  typeTranslation(ui, '失焦前输入');
  await act(async () => { await ui.result.current.flush(); });
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['失焦前输入']);
  await act(async () => { await ui.result.current.flush(); });
  await advance(1000);
  expect(ui.onUpdateRegion).toHaveBeenCalledTimes(1);
});

it('ime_composition_does_not_commit：输入法组合期间拼音串停留再久也不提交，结束后才提交最终文本', async () => {
  const ui = setup();
  act(() => {
    ui.result.current.compositionStart();
    ui.result.current.updateTranslation('n');
    ui.result.current.updateTranslation('ni');
    ui.result.current.updateTranslation('ni hao');
  });
  await advance(3000);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  expect(ui.result.current.draftTr).toBe('ni hao');
  // 浏览器里组合结束事件先于最终文本的输入事件
  act(() => {
    ui.result.current.compositionEnd();
    ui.result.current.updateTranslation('你好');
  });
  await advance(399);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  await advance(1);
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['你好']);
});

it('最终文本先于组合结束事件到达时，同样只提交一次最终文本', async () => {
  const ui = setup();
  act(() => { ui.result.current.compositionStart(); ui.result.current.updateTranslation('ni hao'); });
  act(() => { ui.result.current.updateTranslation('你好'); ui.result.current.compositionEnd(); });
  await advance(399);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  await advance(1);
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['你好']);
});

it('组合进行中失焦 flush 不提交拼音串，草稿保留到组合结束后再提交', async () => {
  const ui = setup();
  act(() => { ui.result.current.compositionStart(); ui.result.current.updateTranslation('ni hao'); });
  await act(async () => { await ui.result.current.flush(); });
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  // 预览没有被清空：这份草稿还在
  expect(previewTexts(ui.onLivePreviewChange).at(-1)).toBe('ni hao');
  act(() => { ui.result.current.compositionEnd(); ui.result.current.updateTranslation('你好'); });
  await advance(400);
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['你好']);
});

it('切到另一个气泡时未提交的草稿立即保存，输入框换成新气泡的内容', async () => {
  const ui = setup();
  const region2 = makeRegion({
    id: 'r2', source_text: '原文二', translated_text: '第二个气泡', manual_edited: true, font_size: 20,
  });
  typeTranslation(ui, '改了一半');
  ui.rerender({ ...ui.options, region: region2 });
  expect(ui.onUpdateRegion.mock.calls.map(([region]) => [region.id, region.translated_text])).toEqual([['r1', '改了一半']]);
  expect(ui.result.current.draftTr).toBe('第二个气泡');
  expect(ui.result.current.draftSrc).toBe('原文二');
  expect(ui.result.current.draftStyle.fs).toBe('20');
  expect(previewTexts(ui.onLivePreviewChange).at(-1)).toBe(null);
  await advance(1000);
  expect(ui.onUpdateRegion).toHaveBeenCalledTimes(1);
});

it('组合还没结束就切走时不保存拼音串，新气泡上的普通输入照常提交', async () => {
  const ui = setup();
  const region2 = makeRegion({ id: 'r2', translated_text: '第二个气泡' });
  act(() => { ui.result.current.compositionStart(); ui.result.current.updateTranslation('ni hao'); });
  ui.rerender({ ...ui.options, region: region2 });
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  expect(ui.result.current.draftTr).toBe('第二个气泡');
  await advance(1000);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  // 组合状态不能被带到现在这个气泡上，否则它之后的输入永远不会保存
  typeTranslation(ui, '新气泡的修改');
  await advance(400);
  expect(ui.onUpdateRegion.mock.calls.map(([region]) => [region.id, region.translated_text])).toEqual([['r2', '新气泡的修改']]);
});

it('没有未提交草稿时切框不保存，草稿跟随新气泡与外部更新', () => {
  const ui = setup();
  const region2 = makeRegion({ id: 'r2', translated_text: '第二个气泡' });
  ui.rerender({ ...ui.options, region: region2 });
  expect(ui.result.current.draftTr).toBe('第二个气泡');
  // 同一个气泡被单框重译之类的外部操作改写
  ui.rerender({ ...ui.options, region: { ...region2, translated_text: '重译后的译文', updated_at: 'v9' } });
  expect(ui.result.current.draftTr).toBe('重译后的译文');
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
});

it('草稿未提交期间外部更新不会覆盖正在输入的内容，保存进行中的输入会再提交一次', async () => {
  const ui = setup();
  const firstSave = deferred<void>();
  ui.onUpdateRegion.mockImplementationOnce(() => firstSave.promise);
  typeTranslation(ui, '第一次');
  // 防抖等待期间页面被流水线刷新：不能把正在输入的内容冲掉
  ui.rerender({ ...ui.options, region: makeRegion({ translated_text: '流水线刷新后的译文', updated_at: 'v2' }) });
  expect(ui.result.current.draftTr).toBe('第一次');
  await advance(400);
  expect(ui.onUpdateRegion).toHaveBeenCalledTimes(1);
  // 保存还没返回时继续输入，父组件又按保存结果回传了新版本
  typeTranslation(ui, '第一次之后继续输入');
  ui.rerender({ ...ui.options, region: makeRegion({ translated_text: '第一次', updated_at: 'v3' }) });
  expect(ui.result.current.draftTr).toBe('第一次之后继续输入');
  await act(async () => { firstSave.resolve(); });
  expect(previewTexts(ui.onLivePreviewChange).at(-1)).toBe('第一次之后继续输入');
  expect(ui.onUpdateRegion).toHaveBeenCalledTimes(1);
  await advance(400);
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['第一次', '第一次之后继续输入']);
});

it('越界的样式数值在提交完成后回写成保存时实际生效的值', async () => {
  const ui = setup();
  act(() => { ui.result.current.updateStyle((draft) => ({ ...draft, lh: '-5' })); });
  expect(ui.result.current.draftStyle.lh).toBe('-5');
  await advance(400);
  expect(ui.onUpdateRegion).toHaveBeenCalledWith(expect.objectContaining({ line_height: 0.8 }), expect.any(Function));
  expect(ui.result.current.draftStyle.lh).toBe('0.8');
});

it('卸载时提交未保存的草稿', () => {
  const ui = setup();
  typeTranslation(ui, '离开前输入');
  ui.unmount();
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['离开前输入']);
});

it('组合进行中卸载不保存拼音串', () => {
  const ui = setup();
  act(() => { ui.result.current.compositionStart(); ui.result.current.updateTranslation('ni hao'); });
  ui.unmount();
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
});

it('挂载时注册 flush、换回调或卸载时注销，注册的函数可直接提交草稿', async () => {
  const registerFlush = vi.fn<NonNullable<Options['registerFlush']>>();
  const ui = setup({ registerFlush });
  const registered = registerFlush.mock.calls.at(-1)?.[0];
  expect(typeof registered).toBe('function');
  typeTranslation(ui, '翻页前输入');
  await act(async () => { await registered?.(); });
  expect(savedTexts(ui.onUpdateRegion)).toEqual(['翻页前输入']);
  // 父组件换了注册函数：旧的被注销，新的拿到的仍是可用的 flush
  const nextRegister = vi.fn<NonNullable<Options['registerFlush']>>();
  ui.rerender({ ...ui.options, registerFlush: nextRegister });
  expect(registerFlush).toHaveBeenLastCalledWith(null);
  expect(typeof nextRegister.mock.calls.at(-1)?.[0]).toBe('function');
  ui.unmount();
  expect(nextRegister).toHaveBeenLastCalledWith(null);
});

it('没有选中气泡时输入不产生草稿，也不保存', async () => {
  const ui = setup({ region: null });
  typeTranslation(ui, '不该生效');
  await advance(400);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  expect(ui.onLivePreviewChange).not.toHaveBeenCalled();
  ui.rerender({ ...ui.options, region: makeRegion() });
  expect(ui.result.current.draftTr).toBe('机器译文');
});

it('提交始终走最新传入的回调，不会用到过期的函数', async () => {
  const ui = setup();
  const latestOnUpdate = vi.fn<Options['onUpdateRegion']>();
  const latestPreview = vi.fn<Options['onLivePreviewChange']>();
  typeTranslation(ui, 'a');
  ui.rerender({ ...ui.options, onUpdateRegion: latestOnUpdate, onLivePreviewChange: latestPreview });
  await advance(400);
  expect(ui.onUpdateRegion).not.toHaveBeenCalled();
  expect(savedTexts(latestOnUpdate)).toEqual(['a']);
  expect(latestPreview).toHaveBeenLastCalledWith(null);
});
