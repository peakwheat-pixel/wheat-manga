import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { PipelineProgressPanel } from '@/components/workbench/PipelineProgressPanel';
import type { PipelineProgressBoard } from '@/components/workbench/usePipelineProgress';
import type { PageItem } from '@/lib/types';

afterEach(() => cleanup());

function makePages(count: number): PageItem[] {
  return Array.from({ length: count }, (_, idx) => ({
    id: `p-${idx + 1}`,
    book_id: 'b1',
    chapter_id: null,
    page_index: idx,
    rel_path: `${idx + 1}.png`,
    width: 800,
    height: 1200,
    is_webtoon_strip: false,
    status: 'failed',
    translate_status: 'failed',
    inpaint_status: 'done',
    error_stage: 'translate',
    error_message: 'RAM low',
    page_locked: false,
    is_trashed: false,
    clean_image_path: null,
    clean_file_missing: false,
    updated_at: '',
  }));
}

function makeBoard(pages: PageItem[]): PipelineProgressBoard {
  return {
    active: false,
    finished: true,
    canceled: false,
    halted: true,
    mode: 'staggered',
    current: 5,
    total: pages.length,
    percent: 100,
    totalElapsedMs: 12000,
    message: '已自动暂停：翻译服务连续 5 页异常',
    steps: [
      { key: 'translate', label: '文本翻译', completed: 0, inProgress: 0, failed: pages.length, total: pages.length, elapsedMs: 1000 },
    ],
    failures: pages.map((p) => ({
      pageId: p.id,
      stage: '文本翻译',
      message: '翻译失败: 本机可用内存不足（剩余 1655 MiB）',
    })),
    failureTotal: pages.length,
    failureSummary: [{ message: '翻译失败: 本机可用内存不足（剩余 1655 MiB）', count: pages.length }],
  };
}

it('限制默认渲染前 100 个失败按钮，并以悬浮弹层展示详情与失败汇总', () => {
  const pages = makePages(150);
  render(
    <PipelineProgressPanel
      board={makeBoard(pages)}
      pages={pages}
      onJumpToPageId={vi.fn()}
      onDismiss={vi.fn()}
    />,
  );

  expect(screen.getByText(/流水线已自动暂停/)).toBeTruthy();

  fireEvent.click(screen.getByRole('button', { name: /步骤详情/ }));

  const popover = screen.getByRole('region', { name: '各阶段执行详情' });
  expect(popover.className).toContain('absolute');
  expect(screen.getByText(/失败原因汇总（共 150 处）/)).toBeTruthy();
  expect(screen.getByText(/150 处：翻译失败: 本机可用内存不足/)).toBeTruthy();

  expect(screen.getAllByRole('button', { name: /^第 \d+ 页 \(文本翻译\)$/ })).toHaveLength(100);

  fireEvent.click(screen.getByRole('button', { name: /展开全部 \(150\)/ }));
  expect(screen.getAllByRole('button', { name: /^第 \d+ 页 \(文本翻译\)$/ })).toHaveLength(150);
});

it('支持点击失败徽章打开悬浮弹层，按 Escape 或点击外部区域关闭', () => {
  const pages = makePages(3);
  render(
    <div>
      <button type="button">外部空白区域</button>
      <PipelineProgressPanel
        board={makeBoard(pages)}
        pages={pages}
        onJumpToPageId={vi.fn()}
        onDismiss={vi.fn()}
      />
    </div>,
  );

  fireEvent.click(screen.getByRole('button', { name: /失败 3/ }));
  expect(screen.getByRole('region', { name: '各阶段执行详情' })).toBeTruthy();

  fireEvent.keyDown(document, { key: 'Escape' });
  expect(screen.queryByRole('region', { name: '各阶段执行详情' })).toBeNull();

  fireEvent.click(screen.getByRole('button', { name: /步骤详情/ }));
  expect(screen.getByRole('region', { name: '各阶段执行详情' })).toBeTruthy();

  fireEvent.mouseDown(screen.getByRole('button', { name: '外部空白区域' }));
  expect(screen.queryByRole('region', { name: '各阶段执行详情' })).toBeNull();
});
