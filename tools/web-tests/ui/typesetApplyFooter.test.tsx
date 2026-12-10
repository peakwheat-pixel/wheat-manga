// 整卷应用排版设置前的确认框（D11，NM-066）：向后端要「会改写多少个气泡」并显示出来，
// 统计完成前不让确认；统计失败时照常允许确认。只应用到当前页时不弹确认框、也不统计。
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import type { ComponentProps } from 'react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';

import { TypesetApplyFooter } from '@/components/workbench/TypesetApplyFooter';
import { api } from '@/lib/tauri';

vi.mock('@/lib/tauri', () => ({ api: { countTypesetTargets: vi.fn() } }));
const countTargets = vi.mocked(api.countTypesetTargets);

beforeAll(() => {
  // jsdom 没有实现原生 <dialog> 的 showModal / close：补一个最小的。它只能验证组件逻辑（打开、文案、按钮是否禁用、
  // 确认与取消的回调），验证不了真实浏览器里的模态性与置顶显示
  HTMLDialogElement.prototype.showModal = function (this: HTMLDialogElement) {
    this.setAttribute('open', '');
  };
  HTMLDialogElement.prototype.close = function (this: HTMLDialogElement, returnValue?: string) {
    if (returnValue !== undefined) this.returnValue = returnValue;
    this.removeAttribute('open');
    this.dispatchEvent(new Event('close'));
  };
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

/** 一个由测试决定何时返回的统计请求 */
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function renderFooter() {
  const onApplyToAll = vi.fn();
  const props: ComponentProps<typeof TypesetApplyFooter> = { bookId: 'book-1', hasActivePage: true, disabled: false, onApplyToAll };
  const view = render(<TypesetApplyFooter {...props} />);
  const dialog = () => screen.getByRole('dialog');
  const confirm = () => within(dialog()).getByRole('button', { name: '应用到整卷' }) as HTMLButtonElement;
  return { ...view, onApplyToAll, dialog, confirm };
}

/** 打开「应用范围设置」面板：范围单选项与「覆盖手动精修」勾选框都在这个面板里 */
function openScopeMenu() {
  fireEvent.click(screen.getByLabelText('应用范围选项'));
}

function openBookConfirm() {
  openScopeMenu();
  fireEvent.click(screen.getByLabelText('整本书全部页'));
  fireEvent.click(screen.getByRole('button', { name: '应用到整卷' }));
}

it('整卷确认框显示后端统计的页数与气泡数，统计完成前不能确认', async () => {
  const pending = deferred<{ pages: number; regions: number }>();
  countTargets.mockReturnValueOnce(pending.promise);
  const { dialog, confirm, onApplyToAll } = renderFooter();
  openBookConfirm();

  expect(countTargets).toHaveBeenCalledWith({ book_id: 'book-1', page_id: null, override_manual: false });
  expect(dialog().textContent).toContain('正在统计会改写的气泡数量');
  expect(confirm().disabled).toBe(true);

  await act(async () => {
    pending.resolve({ pages: 2, regions: 5 });
  });
  expect(dialog().textContent).toContain('将改写 2 页共 5 个气泡');
  expect(confirm().disabled).toBe(false);
  expect(onApplyToAll).not.toHaveBeenCalled();
});

it('点确认之后才真正应用到整卷', async () => {
  countTargets.mockResolvedValue({ pages: 3, regions: 0 });
  const { dialog, onApplyToAll } = renderFooter();
  openBookConfirm();
  await waitFor(() => expect(dialog().textContent).toContain('按当前设置没有会被改写的气泡'));
  expect(onApplyToAll).not.toHaveBeenCalled();

  // jsdom 不处理 method="dialog" 的表单提交：这里按「点确认按钮」在阅读器里产生的结果关闭对话框
  const dlg = screen.getByRole('dialog') as HTMLDialogElement;
  act(() => {
    dlg.close('confirm');
  });
  await waitFor(() => expect(onApplyToAll).toHaveBeenCalledWith('book', false));
});

it('统计失败时说明数量会在完成后给出，并且照常允许确认', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  countTargets.mockRejectedValueOnce(new Error('后端不可用'));
  const { dialog, confirm } = renderFooter();
  openBookConfirm();
  await waitFor(() => expect(dialog().textContent).toContain('未能预先统计会改写的气泡数量'));
  expect(confirm().disabled).toBe(false);
});

it('勾选覆盖手动精修后按该口径统计', async () => {
  countTargets.mockResolvedValue({ pages: 2, regions: 6 });
  const { dialog } = renderFooter();
  openScopeMenu();
  fireEvent.click(screen.getByLabelText('覆盖已手动精修的气泡样式'));
  fireEvent.click(screen.getByLabelText('整本书全部页'));
  fireEvent.click(screen.getByRole('button', { name: '应用到整卷' }));
  expect(countTargets).toHaveBeenCalledWith({ book_id: 'book-1', page_id: null, override_manual: true });
  await waitFor(() => expect(dialog().textContent).toContain('将改写 2 页共 6 个气泡'));
});

it('只应用到当前页时不弹确认框，也不统计', () => {
  const { onApplyToAll } = renderFooter();
  fireEvent.click(screen.getByRole('button', { name: '应用到全部' }));
  expect(onApplyToAll).toHaveBeenCalledWith('page', false);
  expect(countTargets).not.toHaveBeenCalled();
  expect(screen.queryByRole('dialog')).toBeNull();
});
