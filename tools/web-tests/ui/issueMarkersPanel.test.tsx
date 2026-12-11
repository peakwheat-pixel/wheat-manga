import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { IssueMarkersPanel } from '@/components/workbench/IssueMarkersPanel';

const noop = () => {};
afterEach(cleanup);

it('保存备注期间及保存结束后的连续回车都只建一条，按钮仍允许默认备注', async () => {
  let finish!: (ok: boolean) => void;
  const create = vi.fn().mockImplementationOnce(() => new Promise<boolean>((resolve) => { finish = resolve; }))
    .mockResolvedValue(true);
  render(<IssueMarkersPanel issues={[]} pages={[]} activePageId="p1" focusedIssueId={null} pendingPin={null}
    onCreateIssue={create} onCancelPin={noop} onUpdateIssue={noop} onDeleteIssue={noop} onJumpToIssue={noop} />);
  const note = screen.getByPlaceholderText('记录整页问题备注...');
  const submit = screen.getByRole('button', { name: '添加整页问题标记' });
  fireEvent.change(note, { target: { value: '核对译文' } });
  fireEvent.keyDown(note, { key: 'Enter', isComposing: true });
  expect(create).not.toHaveBeenCalled();

  for (let i = 0; i < 3; i += 1) fireEvent.keyDown(note, { key: 'Enter' });
  expect(create).toHaveBeenCalledTimes(1);
  expect(create).toHaveBeenLastCalledWith(expect.objectContaining({ note: '核对译文' }));
  await act(async () => { finish(true); });
  fireEvent.keyDown(note, { key: 'Enter', repeat: true });
  fireEvent.keyDown(note, { key: 'Enter' });
  expect(create).toHaveBeenCalledTimes(1);

  await act(async () => { fireEvent.click(submit); });
  expect(create).toHaveBeenCalledTimes(2);
  expect(create).toHaveBeenLastCalledWith(expect.objectContaining({ note: '译文待核查' }));
});
