import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { setActivity } from '@/lib/workbenchActivity';
import { SettingsPage } from '@/pages/SettingsPage';
import { api } from '@/lib/tauri';
import { drawRegionTextOnCanvas } from '@/lib/textTypesetter';
import { parseTypesetPolicy } from '@/lib/typesetPolicy';
import type { RegionItem } from '@/lib/types';

vi.mock('@/lib/tauri', () => ({
  api: {
    getSettingsMap: vi.fn(), setSettingValue: vi.fn(), listFonts: vi.fn(),
    scanModels: vi.fn(), listProviders: vi.fn(), listPromptTemplates: vi.fn(),
    listBackups: vi.fn(), upsertPromptTemplate: vi.fn(),
  },
}));

const notify = vi.fn();
const page = () => render(<SettingsPage appInfo={null} onRefreshAll={vi.fn()} onNotify={notify} />);
const choose = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
afterEach(() => { cleanup(); setActivity(null); });
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.getSettingsMap).mockResolvedValue({});
  vi.mocked(api.listFonts).mockResolvedValue([]);
  vi.mocked(api.setSettingValue).mockResolvedValue(undefined);
  vi.mocked(api.listPromptTemplates).mockResolvedValue([]);
});

it('分类搜索后按需扫描，单项错误可重试且不破坏已加载的设置', async () => {
  vi.mocked(api.scanModels).mockRejectedValueOnce(new Error('fixture')).mockResolvedValue([]);
  page();
  await screen.findByLabelText('默认行高数值');
  expect(api.scanModels).not.toHaveBeenCalled();
  const search = screen.getByLabelText('搜索设置分类');
  fireEvent.change(search, { target: { value: 'CUDA' } });
  fireEvent.keyDown(search, { key: 'Enter' });
  await screen.findByText('重试');
  choose('重试');
  await screen.findByText(/暂未扫描到/);
  choose('排版样式');
  expect(screen.getByLabelText('默认行高数值')).toHaveProperty('value', '1.15');
  expect(api.getSettingsMap).toHaveBeenCalledTimes(1);
  expect(api.scanModels).toHaveBeenCalledTimes(2);
  expect(api.listProviders).not.toHaveBeenCalled();
});

it('快速连续写入按顺序提交，失败时回滚到已确认值', async () => {
  let done!: () => void;
  vi.mocked(api.setSettingValue).mockImplementationOnce(() => new Promise<void>((r) => { done = r; }))
    .mockRejectedValueOnce(new Error('fixture'));
  page();
  const input = await screen.findByLabelText('默认行高数值');
  for (const value of ['2.75', '3']) {
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
  }
  await waitFor(() => expect(api.setSettingValue).toHaveBeenCalledTimes(1));
  await act(async () => { done(); });
  expect(api.setSettingValue).toHaveBeenLastCalledWith('typeset.default_line_height', 3);
  await waitFor(() => expect(input).toHaveProperty('value', '2.75'));
  expect(notify).toHaveBeenCalledWith('error', expect.stringContaining('保存失败'));
});

it('数字失败立即回滚，字色和自动字号开关控制实际写入参数', async () => {
  vi.mocked(api.setSettingValue).mockRejectedValueOnce(new Error('fixture'));
  page();
  const line = await screen.findByLabelText('默认行高数值');
  fireEvent.change(line, { target: { value: '2' } });
  fireEvent.blur(line);
  await screen.findByText(/部分偏好保存失败/);
  await waitFor(() => expect(line).toHaveProperty('value', '1.15'));
  expect(screen.getByLabelText('默认行高滑块')).toHaveProperty('value', '1.15');
  expect(screen.getByLabelText('默认字色')).toHaveProperty('disabled', false);
  fireEvent.change(screen.getByLabelText('默认字色'), { target: { value: '#314159' } });
  await waitFor(() => expect(api.setSettingValue).toHaveBeenCalledWith('typeset.auto_text_color', false));
  expect(screen.getByLabelText('沿用原文字色')).toHaveProperty('checked', false);
  fireEvent.click(screen.getByLabelText('按气泡面积自动适配字号'));
  expect(screen.getByLabelText('固定字号数值')).toHaveProperty('value', '26');
  await waitFor(() => expect(api.setSettingValue).toHaveBeenCalledWith('typeset.default_text_color', '#314159'));
});

it('模板切换分类保留草稿，保存失败可重试，不错误提示成功', async () => {
  vi.mocked(api.upsertPromptTemplate).mockRejectedValueOnce(new Error('fixture'));
  page();
  choose('提示词模板');
  const name = await screen.findByLabelText('模板名称');
  fireEvent.change(name, { target: { value: '测试模板' } });
  fireEvent.change(screen.getByLabelText('系统指令'), { target: { value: '测试内容' } });
  choose('工作台画布');
  choose('提示词模板');
  choose('添加模板');
  await waitFor(() => expect(notify).toHaveBeenCalledWith('error', expect.any(String)));
  expect(name).toHaveProperty('value', '测试模板');
  expect(notify).not.toHaveBeenCalledWith('info', expect.any(String));
});

it('未安装的已指定模型可清除，发送受控空标识', async () => {
  vi.mocked(api.getSettingsMap).mockResolvedValue({ 'model.active.ocr': 'missing' });
  vi.mocked(api.scanModels).mockResolvedValue([]);
  page();
  choose('模型管理');
  await screen.findByText('指定模型缺失或不可用');
  choose('取消指定');
  await waitFor(() => expect(api.setSettingValue).toHaveBeenCalledWith('model.active.ocr', ''));
});

it('在真实绘制函数中对比未精修区域的字号与颜色，手工字号不变', () => {
  const used: string[] = [];
  const ctx = {
    font: '', fillStyle: '', save: vi.fn(), restore: vi.fn(), translate: vi.fn(), beginPath: vi.fn(),
    rect: vi.fn(), clip: vi.fn(), measureText: () => ({ width: 10 }),
    fillText() { used.push(this.font + ' ' + this.fillStyle); },
  };
  for (const [size, manual] of [[28, false], [42, false], [42, true]] as const) {
    const policy = parseTypesetPolicy({
      'typeset.auto_font_size': false, 'typeset.default_font_size': size,
      'typeset.default_stroke_enabled': false, 'typeset.auto_text_color': false,
      'typeset.default_text_color': '#314159',
    });
    const region = {
      translated_text: '测', writing_mode: 'horizontal', bbox_x: 0.1, bbox_y: 0.1,
      bbox_w: 0.5, bbox_h: 0.5, text_color: '#000000', font_size: 19, manual_edited: manual,
      stroke_width: 0, rotation: 0, line_height: 1.25,
    } as RegionItem;
    drawRegionTextOnCanvas(ctx as unknown as CanvasRenderingContext2D, region, 1200, 1600, [], undefined, policy);
  }
  expect(used).toEqual([expect.stringMatching(/^28px .* #314159$/), expect.stringMatching(/^42px .* #314159$/),
    expect.stringMatching(/^19px .* #000000$/)]);
});

it('流水线执行时保护翻译和模板，结束后解除保护', async () => {
  setActivity('pipeline');
  page();
  choose('提示词模板');
  const input = await screen.findByLabelText('模板名称');
  expect(input.closest('[inert]')).not.toBeNull();
  act(() => setActivity(null));
  expect(input.closest('[inert]')).toBeNull();
});

it('模板保存使用返回的 ID，可直接作为下次工作台默认模板', async () => {
  vi.mocked(api.upsertPromptTemplate).mockResolvedValue({
    id: 'new', name: '新模板', system_prompt: '测试', category: 'custom',
    user_prompt: '补充', is_builtin: false, updated_at: '2026',
  });
  vi.mocked(api.listPromptTemplates).mockResolvedValue([{
    id: 'first', name: '初始', system_prompt: '原始', category: 'custom',
    user_prompt: '', is_builtin: true, updated_at: '2026',
  }]);
  page();
  choose('提示词模板');
  fireEvent.change(await screen.findByLabelText('模板名称'), { target: { value: '新模板' } });
  fireEvent.change(screen.getByLabelText('系统指令'), { target: { value: '测试' } });
  choose('添加模板');
  await screen.findByRole('option', { name: '新模板' });
  fireEvent.change(screen.getByRole('combobox', { name: /工作台默认模板/ }), { target: { value: 'new' } });
  await waitFor(() => expect(api.setSettingValue).toHaveBeenCalledWith('translation.active_template_id', 'new'));
});
