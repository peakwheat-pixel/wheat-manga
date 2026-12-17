import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ReaderNavPanel } from '@/components/reader/ReaderNavPanel';
import { ReaderPagedStage } from '@/components/reader/ReaderPagedStage';
import { ReaderPrefsCard } from '@/components/settings/ReaderPrefsCard';
import {
  DEFAULT_READER_PREFS,
  nonWebtoonDefaultDirection,
  parseReaderPrefs,
  resolveClickTurnDelta,
  resolveReaderKeyAction,
} from '@/lib/readerPrefs';
import { DEFAULT_TYPESET_POLICY } from '@/lib/typesetPolicy';
import type { ChapterSummary, PageItem, ReadingStateItem } from '@/lib/types';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const samplePages: PageItem[] = Array.from({ length: 4 }, (_, i) => ({
  id: `p-${i}`,
  book_id: 'b-1',
  chapter_id: i < 2 ? 'c-1' : 'c-2',
  page_index: i,
  rel_path: `${i + 1}.jpg`,
  width: 800,
  height: 1200,
  is_webtoon_strip: false,
  status: 'done',
  translate_status: 'done',
  inpaint_status: 'done',
  error_stage: null,
  error_message: null,
  page_locked: false,
  is_trashed: false,
  clean_image_path: null,
  clean_file_missing: false,
  updated_at: '2026-12-16T00:00:00Z',
}));

const sampleChapters: ChapterSummary[] = [
  { id: 'c-1', book_id: 'b-1', title: 'Chapter 1', sort_order: 0, source_type: 'folder', source_path: 'c1', page_count: 2, done_count: 2, failed_count: 0, first_page_index: 0, created_at: '', updated_at: '' },
  { id: 'c-2', book_id: 'b-1', title: 'Chapter 2', sort_order: 1, source_type: 'folder', source_path: 'c2', page_count: 2, done_count: 2, failed_count: 0, first_page_index: 2, created_at: '', updated_at: '' },
];

const ltrState: ReadingStateItem = {
  book_id: 'b-1',
  current_page_index: 1,
  scroll_offset_y: 0,
  read_direction: 'ltr',
  layout_mode: 'single',
  bookmarks_json: '[0, 3]',
  updated_at: '',
};

describe('阅读器偏好与键鼠翻页逻辑', () => {
  it('默认方向为左翻并正确解析设置项', () => {
    expect(parseReaderPrefs(null)).toEqual(DEFAULT_READER_PREFS);
    expect(DEFAULT_READER_PREFS.defaultDirection).toBe('ltr');
    expect(parseReaderPrefs({
      'reader.default_direction': 'rtl',
      'reader.mouse_click_turn': false,
      'reader.mouse_wheel_turn': false,
    })).toEqual({ defaultDirection: 'rtl', mouseClickTurn: false, mouseWheelTurn: false });
    expect(nonWebtoonDefaultDirection('webtoon')).toBe('ltr');
    expect(nonWebtoonDefaultDirection('rtl')).toBe('rtl');
  });

  it('鼠标点击左右热区与键盘翻页符合 LTR / RTL 方向', () => {
    expect(resolveClickTurnDelta(0.2, false)).toBe(-1);
    expect(resolveClickTurnDelta(0.5, false)).toBe(0);
    expect(resolveClickTurnDelta(0.8, false)).toBe(1);
    expect(resolveClickTurnDelta(0.2, true)).toBe(1);
    expect(resolveClickTurnDelta(0.8, true)).toBe(-1);

    expect(resolveReaderKeyAction({ key: 'ArrowLeft' }, 'single', false)).toEqual({ type: 'step', delta: -1 });
    expect(resolveReaderKeyAction({ key: 'd' }, 'single', false)).toEqual({ type: 'step', delta: 1 });
    expect(resolveReaderKeyAction({ key: 'a' }, 'single', true)).toEqual({ type: 'step', delta: 1 });
    expect(resolveReaderKeyAction({ key: ' ', shiftKey: true }, 'single', false)).toEqual({ type: 'step', delta: -1 });
    expect(resolveReaderKeyAction({ key: 't' }, 'single', false)).toEqual({ type: 'toggle_nav' });
    expect(resolveReaderKeyAction({ key: ']' }, 'strip', false)).toEqual({ type: 'step', delta: 1 });
    expect(resolveReaderKeyAction({ key: 'ArrowLeft' }, 'strip', false)).toBeNull();
  });
});

describe('阅读器设置卡片、目录侧栏与鼠标翻页交互', () => {
  it('ReaderPrefsCard 默认选中左翻并保存设置键', () => {
    const onSetSetting = vi.fn().mockResolvedValue(undefined);
    render(<ReaderPrefsCard settingsMap={{}} onSetSetting={onSetSetting} />);
    const select = screen.getByLabelText('默认翻页方向') as HTMLSelectElement;
    expect(select.value).toBe('ltr');
    fireEvent.change(select, { target: { value: 'rtl' } });
    fireEvent.click(screen.getByLabelText('开启鼠标点击画面左右翻页'));
    fireEvent.click(screen.getByLabelText('开启单页与双页滚轮翻页'));
    expect(onSetSetting.mock.calls).toEqual([
      ['reader.default_direction', 'rtl'],
      ['reader.mouse_click_turn', false],
      ['reader.mouse_wheel_turn', false],
    ]);
  });

  it('ReaderNavPanel 支持目录跳转、书签跳转与页面快速跳页', () => {
    const onJump = vi.fn();
    const onChangeTab = vi.fn();
    const { rerender } = render(
      <ReaderNavPanel
        pages={samplePages}
        chapters={sampleChapters}
        pageIdx={0}
        bookmarks={[3]}
        issues={[]}
        activeTab="toc"
        onChangeTab={onChangeTab}
        onJumpToPage={onJump}
        onClose={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByText('2. Chapter 2'));
    expect(onJump).toHaveBeenLastCalledWith(2);
    fireEvent.click(screen.getByText('第 4 页'));
    expect(onJump).toHaveBeenLastCalledWith(3);

    rerender(
      <ReaderNavPanel
        pages={samplePages}
        chapters={sampleChapters}
        pageIdx={0}
        bookmarks={[3]}
        issues={[]}
        activeTab="pages"
        onChangeTab={onChangeTab}
        onJumpToPage={onJump}
        onClose={vi.fn()}
      />,
    );
    const input = screen.getByLabelText('快速跳转页码');
    fireEvent.change(input, { target: { value: '3' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onJump).toHaveBeenLastCalledWith(2);
  });

  it('ReaderPagedStage 支持鼠标点击两侧、滚轮和侧键翻页，打点模式下禁用点击翻页', () => {
    const onStepPage = vi.fn();
    const { rerender } = render(
      <ReaderPagedStage
        pages={samplePages}
        pageIdx={1}
        state={ltrState}
        coverSingle
        regionsMap={{}}
        issuesByPage={new Map()}
        fonts={[]}
        typesetPolicy={DEFAULT_TYPESET_POLICY}
        showTranslated
        pinMode={false}
        mouseClickTurn
        mouseWheelTurn
        onEnsureRegions={vi.fn()}
        onPinAt={vi.fn()}
        onStepPage={onStepPage}
      />,
    );
    const stage = screen.getByTestId('reader-paged-stage');
    vi.spyOn(stage, 'getBoundingClientRect').mockReturnValue({
      left: 0, top: 0, width: 1000, height: 800, right: 1000, bottom: 800, x: 0, y: 0, toJSON: () => ({}),
    });
    // 点击右侧热区 -> LTR 下一页 (+1)；中间区域不触发；点击左侧热区 -> 上一页 (-1)
    fireEvent.click(stage, { clientX: 850, button: 0 });
    fireEvent.click(stage, { clientX: 500, button: 0 });
    fireEvent.click(stage, { clientX: 150, button: 0 });
    // 滚轮向下（支持 DOM_DELTA_LINE=1，deltaY=3）-> 下一页 (+1)；鼠标侧键后退 -> 上一页 (-1)
    fireEvent.wheel(stage, { deltaY: 3, deltaMode: 1 });
    fireEvent.mouseUp(stage, { button: 3 });
    expect(onStepPage.mock.calls).toEqual([[1], [-1], [1], [-1]]);

    onStepPage.mockClear();
    rerender(
      <ReaderPagedStage
        pages={samplePages}
        pageIdx={1}
        state={ltrState}
        coverSingle
        regionsMap={{}}
        issuesByPage={new Map()}
        fonts={[]}
        typesetPolicy={DEFAULT_TYPESET_POLICY}
        showTranslated
        pinMode
        mouseClickTurn
        mouseWheelTurn
        onEnsureRegions={vi.fn()}
        onPinAt={vi.fn()}
        onStepPage={onStepPage}
      />,
    );
    fireEvent.click(stage, { clientX: 850, button: 0 });
    expect(onStepPage).not.toHaveBeenCalled();
  });

  it('从目录切到页面标签后虚拟滚动容器正常绑定并响应滚动', () => {
    const manyPages: PageItem[] = Array.from({ length: 80 }, (_, i) => ({
      ...samplePages[0],
      id: `mp-${i}`,
      chapter_id: null,
      page_index: i,
    }));
    const onJump = vi.fn();
    const { rerender } = render(
      <ReaderNavPanel
        pages={manyPages}
        chapters={[]}
        pageIdx={0}
        bookmarks={[]}
        issues={[]}
        activeTab="toc"
        onChangeTab={vi.fn()}
        onJumpToPage={onJump}
        onClose={vi.fn()}
      />,
    );
    rerender(
      <ReaderNavPanel
        pages={manyPages}
        chapters={[]}
        pageIdx={0}
        bookmarks={[]}
        issues={[]}
        activeTab="pages"
        onChangeTab={vi.fn()}
        onJumpToPage={onJump}
        onClose={vi.fn()}
      />,
    );
    const list = screen.getByTestId('reader-page-browser-list');
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
      cb(0);
      return 1;
    });
    Object.defineProperty(list, 'scrollTop', { value: 6800, configurable: true });
    fireEvent.scroll(list);
    expect(screen.getByText('P51')).toBeTruthy();
  });
});
