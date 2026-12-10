// 错误边界的行为回归（D5，NM-068）：顶层与页面级兜底界面各自的文案和按钮；
// 应用里一个页面渲染出错时，只替换那一页，导航与其余页面照常可用。
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import App from '@/App';
import { ErrorBoundary } from '@/components/ErrorBoundary';

const pageMocks = vi.hoisted(() => ({ settingsThrows: vi.fn() }));

vi.mock('@/lib/tauri', () => ({
  api: {
    getAppInfo: async () => ({ version: '0.0.0-test' }),
    listBooks: async () => [],
    getOrCreateQuickWorkspace: vi.fn(),
  },
}));
// 四个一级页面换成只输出一行字的替身：设置页按开关抛错，其余页只用来确认外壳还能切页
vi.mock('@/pages/SettingsPage', async () => {
  const { createElement } = await import('react');
  return {
    SettingsPage: () => {
      pageMocks.settingsThrows();
      return createElement('p', null, '设置页面标记');
    },
  };
});
vi.mock('@/pages/BookshelfPage', async () => {
  const { createElement } = await import('react');
  return { BookshelfPage: () => createElement('p', null, '书架页面标记') };
});
vi.mock('@/pages/WorkbenchPage', async () => {
  const { createElement } = await import('react');
  return { WorkbenchPage: () => createElement('p', null, '工作台页面标记') };
});
vi.mock('@/pages/ReaderPage', async () => {
  const { createElement } = await import('react');
  return { ReaderPage: () => createElement('p', null, '阅读器页面标记') };
});

beforeEach(() => {
  pageMocks.settingsThrows.mockReset();
  // 错误边界会把异常打到控制台：这里只压掉输出，断言看界面
  vi.spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(() => {
  // 没有开启 vitest globals，Testing Library 不会自动卸载组件，这里显式清理
  cleanup();
  vi.restoreAllMocks();
});

function Boom(): never {
  throw new Error('渲染失败标记');
}

it('顶层兜底占满视口，只提供重新加载，不提供重试', () => {
  render(
    <ErrorBoundary>
      <Boom />
    </ErrorBoundary>,
  );
  const alert = screen.getByRole('alert');
  expect(alert.className).toContain('min-h-screen');
  expect(alert.className).not.toContain('min-h-full');
  expect(screen.getByText('界面出现未预期的错误')).toBeTruthy();
  expect(screen.getByText('渲染失败标记')).toBeTruthy();
  expect(screen.getByRole('button', { name: '重新加载界面' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: '重试' })).toBeNull();
});

it('页面级兜底只占满内容区、写明是哪一页，重试后重新渲染该页', () => {
  let broken = true;
  function Flaky() {
    if (broken) throw new Error('工作台渲染失败');
    return <p>重试后的页面内容</p>;
  }
  render(
    <ErrorBoundary scope="工作台">
      <Flaky />
    </ErrorBoundary>,
  );
  const alert = screen.getByRole('alert');
  expect(alert.className).toContain('min-h-full');
  expect(alert.className).not.toContain('min-h-screen');
  expect(screen.getByText('工作台出现未预期的错误')).toBeTruthy();
  expect(screen.getByText(/其他页面不受影响/)).toBeTruthy();
  expect(screen.getByText(/尚未保存的精修修改可能已经丢失/)).toBeTruthy();
  expect(screen.queryByText('界面出现未预期的错误')).toBeNull();
  expect(screen.getByText('工作台渲染失败')).toBeTruthy();

  broken = false;
  fireEvent.click(screen.getByRole('button', { name: '重试' }));
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.getByText('重试后的页面内容')).toBeTruthy();
});

it('应用里一个页面出错时只替换那一页，导航与其余页面照常可用', async () => {
  pageMocks.settingsThrows.mockImplementation(() => {
    throw new Error('设置页渲染失败');
  });
  render(<App />);
  expect(await screen.findByText('书架页面标记')).toBeTruthy();

  fireEvent.click(screen.getByRole('button', { name: '设置' }));
  expect(await screen.findByText('设置出现未预期的错误')).toBeTruthy();
  // 顶层兜底没有触发：它的标题是「界面出现未预期的错误」
  expect(screen.queryByText('界面出现未预期的错误')).toBeNull();

  fireEvent.click(screen.getByRole('button', { name: '工作台' }));
  expect(await screen.findByText('工作台页面标记')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();

  // 切回出错的页等于重新进入：仍然出错，仍然由页面级兜底接住
  fireEvent.click(screen.getByRole('button', { name: '设置' }));
  expect(await screen.findByText('设置出现未预期的错误')).toBeTruthy();
  expect(screen.getByRole('button', { name: '重试' })).toBeTruthy();
});
