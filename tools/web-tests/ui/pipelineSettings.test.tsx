import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { open } from '@tauri-apps/plugin-dialog';

import { PipelineDefaultsCard } from '@/components/settings/PipelineDefaultsCard';
import { PipelineNumber } from '@/components/settings/PipelineNumber';

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));

afterEach(() => cleanup());

it('显示各流水线设置的默认值和真实作用范围说明', () => {
  render(<PipelineDefaultsCard settingsMap={{}} onSetSetting={vi.fn().mockResolvedValue(undefined)} />);

  expect(screen.getByText(/新导入书籍的拟声词默认策略/)).toBeTruthy();
  expect(screen.getByText(/不会改变已有书籍设置/)).toBeTruthy();
  expect(screen.getByText(/仅 RF-DETR 实现此设置/)).toBeTruthy();
  expect(screen.getByLabelText('翻译请求超时数值')).toHaveProperty('value', '120');
  expect(screen.getByLabelText('翻译并发页数数值')).toHaveProperty('value', '2');
  expect(screen.getByLabelText('闲置时间数值')).toHaveProperty('value', '300');
  expect(screen.getByLabelText('擦除范围扩展数值')).toHaveProperty('value', '0');
  expect(screen.getByLabelText('文字检测置信度阈值数值')).toHaveProperty('value', '0.28');
});

it('闲置自动释放可设置支持范围内的具体等待秒数', () => {
  const onSetSetting = vi.fn().mockResolvedValue(undefined);
  render(<PipelineDefaultsCard settingsMap={{ 'vram.idle_auto_release_secs': 300 }} onSetSetting={onSetSetting} />);
  const input = screen.getByLabelText('闲置时间数值');

  fireEvent.change(input, { target: { value: '900' } });
  fireEvent.blur(input);

  expect(onSetSetting).toHaveBeenCalledWith('vram.idle_auto_release_secs', 900);
});

it('闲置自动释放关闭时禁用结束本机服务的选项', () => {
  render(<PipelineDefaultsCard settingsMap={{ 'vram.idle_auto_release_secs': 0 }} onSetSetting={vi.fn()} />);

  expect(screen.getByLabelText('闲置释放时结束本软件启动的本机翻译服务')).toHaveProperty('disabled', true);
  expect(screen.queryByLabelText('闲置时间数值')).toBeNull();
});

it('翻译超时接受后端支持范围内的自定义秒数', () => {
  const onSetSetting = vi.fn().mockResolvedValue(undefined);
  render(<PipelineDefaultsCard settingsMap={{}} onSetSetting={onSetSetting} />);
  const input = screen.getByLabelText('翻译请求超时数值');

  fireEvent.change(input, { target: { value: '75' } });
  fireEvent.blur(input);

  expect(onSetSetting).toHaveBeenCalledWith('translation.timeout_secs', 75);
});

it('翻译并发页数支持提交合法的 1-8 数值', () => {
  const onSetSetting = vi.fn().mockResolvedValue(undefined);
  render(<PipelineDefaultsCard settingsMap={{}} onSetSetting={onSetSetting} />);
  const input = screen.getByLabelText('翻译并发页数数值');

  fireEvent.change(input, { target: { value: '4' } });
  fireEvent.blur(input);

  expect(onSetSetting).toHaveBeenCalledWith('translation.concurrency', 4);
});

it('释放滑块时保存一次，随后 blur 不会重复提交', () => {
  const onSetSetting = vi.fn().mockResolvedValue(undefined);
  render(<PipelineDefaultsCard settingsMap={{}} onSetSetting={onSetSetting} />);
  const slider = screen.getByLabelText('擦除范围扩展滑块');

  fireEvent.change(slider, { target: { value: '3' } });
  fireEvent.pointerUp(slider);
  fireEvent.blur(slider);

  expect(onSetSetting).toHaveBeenCalledTimes(1);
  expect(onSetSetting).toHaveBeenCalledWith('inpaint.mask_dilate_offset', 3);
});

it('数值输入提交合法值，越界值在失焦时恢复且不保存', () => {
  const onCommit = vi.fn();
  render(<PipelineNumber label="检测阈值" value={0.28} min={0.15} max={0.65} step={0.01} unit="" description="" onCommit={onCommit} />);
  const input = screen.getByLabelText('检测阈值数值');

  fireEvent.change(input, { target: { value: '0.42' } });
  fireEvent.blur(input);
  expect(onCommit).toHaveBeenCalledWith(0.42);

  fireEvent.change(input, { target: { value: '0.9' } });
  fireEvent.blur(input);
  expect(onCommit).toHaveBeenCalledTimes(1);
  expect(input).toHaveProperty('value', '0.28');
});

it('收到保存失败版本变化后将未保存的滑块草稿回滚', () => {
  const onCommit = vi.fn();
  const props = { label: '掩膜扩展', value: 0, min: -6, max: 12, step: 1, unit: ' px', description: '', onCommit, saveRevision: 0 };
  const view = render(<PipelineNumber {...props} />);
  const slider = screen.getByLabelText('掩膜扩展滑块');

  fireEvent.change(slider, { target: { value: '5' } });
  expect(slider).toHaveProperty('value', '5');
  view.rerender(<PipelineNumber {...props} saveRevision={1} />);

  expect(slider).toHaveProperty('value', '0');
  expect(screen.getByLabelText('掩膜扩展数值')).toHaveProperty('value', '0');
  expect(onCommit).not.toHaveBeenCalled();
});

it('支持手动输入、选择目录与清空本机模型服务临时缓存目录', async () => {
  const onSetSetting = vi.fn().mockResolvedValue(undefined);
  vi.mocked(open).mockResolvedValue('D:\\Cache\\basalt');

  render(<PipelineDefaultsCard settingsMap={{ 'llm.cache_dir': 'C:\\Old\\cache' }} onSetSetting={onSetSetting} />);
  const input = screen.getByLabelText('本机模型服务临时缓存目录') as HTMLInputElement;
  expect(input.value).toBe('C:\\Old\\cache');

  fireEvent.change(input, { target: { value: 'E:\\Temp\\basalt' } });
  fireEvent.click(screen.getByRole('button', { name: '保存' }));
  expect(onSetSetting).toHaveBeenCalledWith('llm.cache_dir', 'E:\\Temp\\basalt');

  fireEvent.click(screen.getByRole('button', { name: '选择目录' }));
  await waitFor(() => expect(onSetSetting).toHaveBeenCalledWith('llm.cache_dir', 'D:\\Cache\\basalt'));

  fireEvent.click(screen.getByRole('button', { name: '恢复默认' }));
  expect(onSetSetting).toHaveBeenCalledWith('llm.cache_dir', '');
});
