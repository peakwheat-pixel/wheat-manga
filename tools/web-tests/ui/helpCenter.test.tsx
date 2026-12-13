import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { HelpCenter } from '@/components/HelpCenter';

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
});
afterEach(cleanup);

it('折叠侧栏时仍有手册入口，打开前不加载，关闭后释放页面', () => {
  render(<HelpCenter activeTab="reader" collapsed />);
  expect(screen.queryByTitle('用户手册')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '使用帮助' }));
  const frame = screen.getByTitle('用户手册');
  expect(frame.getAttribute('src')).toBe('/help.html#pREADME');
  expect(frame.getAttribute('sandbox')).not.toContain('allow-same-origin');
  fireEvent(screen.getByRole('dialog'), new Event('close'));
  expect(screen.queryByTitle('用户手册')).toBeNull();
});

it.each([['bookshelf', 'p06'], ['reader', 'p10'], ['workbench', 'p09'], ['settings', 'p12']] as const)(
  'F1 定位 %s 并隔离底层快捷键', (activeTab, id) => {
    render(<HelpCenter activeTab={activeTab} collapsed={false} />);
    expect(fireEvent.keyDown(window, { key: 'F1' })).toBe(false);
    expect(screen.getByTitle('用户手册').getAttribute('src')).toBe('/help.html#' + id);
    const underlying = vi.fn();
    window.addEventListener('keydown', underlying);
    fireEvent.keyDown(window, { key: 'Delete' });
    window.removeEventListener('keydown', underlying);
    expect(underlying).not.toHaveBeenCalled();
  },
);

it('弹窗优先于当前设置子页', () => {
  render(<><HelpCenter activeTab="settings" collapsed={false} />
    <main><div data-help-topic="p05" /><dialog open data-help-topic="p11"><button>导出</button></dialog></main></>);
  screen.getByText('导出').focus();
  fireEvent.keyDown(window, { key: 'F1' });
  expect(screen.getByTitle('用户手册').getAttribute('src')).toBe('/help.html#p11');
});
