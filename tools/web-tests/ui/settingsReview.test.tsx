import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ExportBookModal } from '@/components/export/ExportBookModal';
import { CanvasTopBar } from '@/components/workbench/CanvasTopBar';
import { PipelineNumber } from '@/components/settings/PipelineNumber';
import { ModelsSection } from '@/components/settings/ModelsSection';
import type { BookSummary, ModelPluginInfo } from '@/lib/types';

vi.mock('@/lib/tauri', () => ({ api: {
  previewUpscaler: async () => ({ id: 'chosen', origin: 'https://chosen.invalid', fingerprint: 'f' }),
} }));
vi.mock('@/lib/pageRasterizer', () => ({ rasterizePageToBytes: vi.fn() }));
HTMLDialogElement.prototype.showModal = function () { this.open = true; };
HTMLDialogElement.prototype.close = function () { this.open = false; };
afterEach(cleanup);

it('每次启用 HTTP 超分时要求确认选定接收方', async () => {
  render(<ExportBookModal open book={{ id: 'b' } as BookSummary} onClose={vi.fn()} onNotify={vi.fn()} />);
  const toggle = await screen.findByLabelText(/启用超分模型放大.*chosen/);
  const submit = screen.getByText('选择路径并导出') as HTMLButtonElement;
  fireEvent.click(toggle);
  expect(submit.disabled).toBe(true);
  fireEvent.click(screen.getByLabelText(/同意本次导出.*chosen.invalid/));
  expect(submit.disabled).toBe(false);
  fireEvent.click(toggle);
  fireEvent.click(toggle);
  expect(submit.disabled).toBe(true);
});

it('无密钥授权需确认并传递原端点', () => {
  const save = vi.fn();
  const endpoint = 'https://remote.invalid/plugin';
  const model = { id: 'remote', name: 'remote', backend: 'http_plugin', task: 'upscale',
    arch: 'test', languages: [], dir_path: '', sha256_verified: null, total_bytes: 0, error: null,
    weights_ready: true, defaults: { endpoint } } as ModelPluginInfo;
  render(<ModelsSection models={[model]} modelsDir="" activeModels={{}} onSaveHttpSecret={save}
    onDeleteHttpSecret={vi.fn()} onSelectActiveModel={vi.fn()} onRefresh={vi.fn()} onOpenDir={vi.fn()} />);
  expect((screen.getByRole('button', { name: '设为默认' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByText('无密钥授权'));
  expect(save).not.toHaveBeenCalled();
  const dialog = screen.getByText('允许访问').closest('dialog')!;
  expect(dialog.open).toBe(true);
  dialog.returnValue = 'confirm';
  fireEvent(dialog, new Event('close'));
  expect(save).toHaveBeenCalledWith('remote', '', 'upscale', endpoint, true);
});

it('固定字号隐藏微调，自动模式可恢复', () => {
  const props = { activePage: {}, boxPaddingPx: 0, zoomPct: 100 } as React.ComponentProps<typeof CanvasTopBar>;
  const view = render(<CanvasTopBar {...props} fontSizeOffset={null} />);
  expect(screen.queryByText('字号')).toBeNull();
  view.rerender(<CanvasTopBar {...props} fontSizeOffset={0} />);
  expect(screen.getByText('字号')).toBeTruthy();
});

it('同一批次保存失败后即使原值不变也回滚输入和滑块', () => {
  const props = { value: 12, min: 8, max: 40, step: 1, label: '字号', unit: '', description: '', onCommit: vi.fn() };
  const view = render(<PipelineNumber {...props} />);
  const input = screen.getByRole('spinbutton') as HTMLInputElement;
  fireEvent.change(input, { target: { value: '30' } });
  fireEvent.blur(input);
  expect(props.onCommit).toHaveBeenCalledWith(30);
  view.rerender(<PipelineNumber {...props} saveRevision={1} />);
  expect(input.value).toBe('12');
  expect((screen.getByRole('slider') as HTMLInputElement).value).toBe('12');
});
