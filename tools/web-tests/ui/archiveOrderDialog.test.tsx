import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';

import { ArchiveOrderDialog } from '@/components/bookshelf/ArchiveOrderDialog';
import { trackReadingSave } from '@/lib/readingSaves';
import { api } from '@/lib/tauri';
import type { ArchiveOrderSection } from '@/lib/tauri_bookshelf';

vi.mock('@/lib/tauri', () => ({
  api: { previewArchiveOrder: vi.fn(), applyArchiveOrder: vi.fn() },
  nmPageRawUrl: (id: string) => `http://nm.localhost/page/${id}/raw`,
}));

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it('人工核对时必须选定预览，并等阅读进度保存后才提交该章节的令牌', async () => {
  const section: ArchiveOrderSection = {
    chapter_id: 'legacy-chapter', title: '原卷', status: 'review', message: '请核对来源',
    choices: [{ token: 'preview-token', label: '按 Shift-JIS', moves: [{
      page_id: 'original-page', original_name: 'éá.png', sort_name: 'あ.png', from: 3, to: 2, is_trashed: false,
    }] }],
  };
  vi.mocked(api.previewArchiveOrder).mockResolvedValueOnce([section]);
  vi.mocked(api.previewArchiveOrder).mockResolvedValue([{ ...section, status: 'unchanged', message: null, choices: [] }]);
  vi.mocked(api.applyArchiveOrder).mockResolvedValue(1);
  const onApplied = vi.fn().mockResolvedValue(undefined);
  let finishReading!: () => void;
  void trackReadingSave('original-book', new Promise<void>((resolve) => { finishReading = resolve; }));

  render(<ArchiveOrderDialog bookId="original-book" onClose={() => {}} onApplied={onApplied} />);
  await screen.findByText('请核对来源');
  const confirm = screen.getByRole<HTMLButtonElement>('button', { name: '确认修正页序' });
  expect(confirm.disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('拟用页序'), { target: { value: 'preview-token' } });
  expect(screen.getByText('第 4 页 → 第 3 页')).toBeTruthy();
  fireEvent.click(confirm);
  expect(api.applyArchiveOrder).not.toHaveBeenCalled();

  await act(async () => { finishReading(); });
  await waitFor(() => expect(api.applyArchiveOrder).toHaveBeenCalledWith('original-book', 'legacy-chapter', 'preview-token'));
  expect(onApplied).toHaveBeenCalledWith(1);
  expect(confirm.disabled).toBe(true);
});
