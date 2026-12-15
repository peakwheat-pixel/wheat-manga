import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { ProvidersSection } from '@/components/settings/ProvidersSection';
import type { ComponentProps } from 'react';
import type { ProviderConfig } from '@/lib/types';

const apiMock = vi.hoisted(() => ({
  testProviderConnection: vi.fn(),
  fetchProviderModels: vi.fn(),
}));
vi.mock('@/lib/tauri', () => ({ api: apiMock }));

const provider: ProviderConfig = {
  provider_id: 'ollama-local', name: '本地 Ollama', base_url: 'http://127.0.0.1:11434/v1',
  model: 'qwen3.5:9b', vlm_enabled: true, disable_thinking: true, has_secret: true,
};

function renderSettings(overrides: Partial<ComponentProps<typeof ProvidersSection>> = {}) {
  const props = {
    providers: [provider], activeProviderId: provider.provider_id,
    onSelectActiveProvider: vi.fn().mockResolvedValue(undefined),
    onSaveProvider: vi.fn().mockResolvedValue(true),
    onDeleteProvider: vi.fn().mockResolvedValue(undefined),
    onDeleteSecret: vi.fn().mockResolvedValue(undefined),
    onNotify: vi.fn(),
    ...overrides,
  };
  return { ...render(<ProvidersSection {...props} />), props };
}

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function () { this.open = true; };
  HTMLDialogElement.prototype.close = function () { this.open = false; };
});
beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

it('端点修改关闭 VLM 并使探测过期，保存需重新确认新端点与凭据', async () => {
  let finishProbe!: (value: string) => void;
  apiMock.testProviderConnection.mockReturnValueOnce(new Promise<string>((resolve) => { finishProbe = resolve; }));
  const { props } = renderSettings();

  fireEvent.click(screen.getByRole('button', { name: '测试连接' }));
  fireEvent.change(screen.getByLabelText('本机启动命令'), { target: { value: 'old-local.exe' } });
  fireEvent.change(screen.getByPlaceholderText('Base URL'), { target: { value: 'https://api.example.test/v1' } });
  expect((screen.getByLabelText('允许发送漫画预览图') as HTMLInputElement).checked).toBe(false);
  expect(screen.getByPlaceholderText('端点已变更，请重新输入 API Key')).toBeTruthy();
  expect(screen.getByLabelText('本机启动命令')).toHaveProperty('value', '');
  expect(screen.getByLabelText('本机启动命令')).toHaveProperty('disabled', true);
  expect(screen.queryByText('端点测试旧结果')).toBeNull();
  await act(async () => finishProbe('端点测试旧结果'));
  expect(screen.queryByText('端点测试旧结果')).toBeNull();
  expect(props.onNotify).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: '测试连接' }));
  expect(apiMock.testProviderConnection).toHaveBeenCalledTimes(1);
  expect(props.onNotify).toHaveBeenCalledWith('info', '此供应商有未保存修改，请先点击「保存」后再测试连接');

  fireEvent.click(screen.getByLabelText('允许发送漫画预览图'));
  fireEvent.change(screen.getByPlaceholderText('端点已变更，请重新输入 API Key'), { target: { value: 'new-secret' } });
  fireEvent.click(screen.getByRole('button', { name: '保存' }));
  await waitFor(() => expect(props.onSaveProvider).toHaveBeenCalledWith(expect.objectContaining({
    base_url: 'https://api.example.test/v1', vlm_enabled: true, api_key: 'new-secret',
  })));
});

it('选择本地预设后手动更换地址会关闭 VLM，看图权限需重新启用', () => {
  renderSettings({ providers: [], activeProviderId: 'missing' });
  fireEvent.click(screen.getByRole('button', { name: '新增供应商' }));
  fireEvent.click(screen.getByRole('button', { name: 'LM Studio' }));
  fireEvent.change(screen.getByPlaceholderText('API Key (可选)'), { target: { value: 'secret-from-previous-draft' } });
  fireEvent.change(screen.getByPlaceholderText(/启动命令/), { target: { value: 'old-local-server.exe' } });
  fireEvent.click(screen.getByRole('button', { name: 'Ollama 本地' }));
  expect((screen.getByPlaceholderText('API Key (可选)') as HTMLInputElement).value).toBe('');
  expect((screen.getByPlaceholderText(/启动命令/) as HTMLInputElement).value).toBe('');
  expect((screen.getByLabelText('允许发送漫画预览图') as HTMLInputElement).checked).toBe(true);
  fireEvent.change(screen.getByPlaceholderText('API Key (可选)'), { target: { value: 'local-key' } });
  fireEvent.change(screen.getByPlaceholderText(/启动命令/), { target: { value: 'ollama serve' } });
  fireEvent.change(screen.getByLabelText('接口地址'), { target: { value: 'https://remote.example.test/v1' } });
  expect((screen.getByLabelText('允许发送漫画预览图') as HTMLInputElement).checked).toBe(false);
  expect((screen.getByPlaceholderText('API Key (可选)') as HTMLInputElement).value).toBe('');
  expect(screen.queryByPlaceholderText(/启动命令/)).toBeNull();
  fireEvent.change(screen.getByLabelText('接口地址'), { target: { value: 'http://localhost:8080/v1' } });
  expect((screen.getByPlaceholderText(/启动命令/) as HTMLInputElement).value).toBe('');
});

it('新增供应商表单会拦截无效地址和缺少必填字段', () => {
  renderSettings({ providers: [], activeProviderId: 'missing' });
  fireEvent.click(screen.getByRole('button', { name: '新增供应商' }));
  expect((screen.getByRole('button', { name: '添加并保存' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('供应商标识'), { target: { value: 'sample-provider' } });
  fireEvent.change(screen.getByPlaceholderText('显示名称 (如 DeepSeek 云端)'), { target: { value: 'Sample' } });
  fireEvent.change(screen.getByLabelText('接口地址'), { target: { value: 'https://example.test/v1' } });
  fireEvent.change(screen.getByPlaceholderText('模型名'), { target: { value: 'sample-model' } });
  expect((screen.getByRole('button', { name: '添加并保存' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.change(screen.getByLabelText('接口地址'), { target: { value: 'https://example.test/v1?token=secret' } });
  expect((screen.getByRole('button', { name: '添加并保存' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByText(/查询参数/)).toBeTruthy();
});

it('默认服务不可删除，并可在默认 ID 失效时显式重新选择', () => {
  const active = renderSettings();
  expect((screen.getByRole('button', { name: '删除' }) as HTMLButtonElement).disabled).toBe(true);
  active.unmount();

  const onSelect = vi.fn().mockResolvedValue(undefined);
  renderSettings({ providers: [{ ...provider, provider_id: 'other', name: '备用服务' }], activeProviderId: 'missing', onSelectActiveProvider: onSelect });
  fireEvent.change(screen.getByLabelText('重新选择默认翻译服务'), { target: { value: 'other' } });
  expect(onSelect).toHaveBeenCalledWith('other');
});

it('确认清除凭据后会清空未保存密钥并使正在进行的探测失效', async () => {
  let finishProbe!: (value: string) => void;
  apiMock.testProviderConnection.mockReturnValueOnce(new Promise<string>((resolve) => { finishProbe = resolve; }));
  const { props } = renderSettings();
  fireEvent.click(screen.getByRole('button', { name: '测试连接' }));
  fireEvent.change(screen.getByPlaceholderText('留空保留现有凭据，输入则更新'), { target: { value: 'stale-secret-draft' } });
  fireEvent.click(screen.getByRole('button', { name: '清除 Key' }));
  const dialog = screen.getByRole('dialog', { name: '确认清除该供应商的 API Key？' }) as HTMLDialogElement;
  dialog.returnValue = 'confirm';
  fireEvent(dialog, new Event('close'));
  await waitFor(() => expect(props.onDeleteSecret).toHaveBeenCalledWith(provider.provider_id));
  expect((screen.getByPlaceholderText('留空保留现有凭据，输入则更新') as HTMLInputElement).value).toBe('');
  await act(async () => finishProbe('旧连接结果'));
  expect(screen.queryByText('旧连接结果')).toBeNull();
  expect(props.onNotify).not.toHaveBeenCalled();
});
