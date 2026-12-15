import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FontsManageCard } from '@/components/settings/FontsManageCard';
import { ModelsSection } from '@/components/settings/ModelsSection';
import { ProviderAddForm } from '@/components/settings/ProviderAddForm';
import { PROVIDER_PRESETS, providerGroup } from '@/components/settings/providerPresets';
import { GlossaryModal } from '@/components/workbench/GlossaryModal';
import { api } from '@/lib/tauri';
import type { FontItem, ModelPluginInfo } from '@/lib/types';

HTMLDialogElement.prototype.showModal = function () { this.open = true; };
HTMLDialogElement.prototype.close = function () { this.open = false; };

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it('从字体预览应用系统字体到旁白，写入实际排版键', async () => {
  const save = vi.fn();
  const fonts = [{ source: 'system', name: 'msyh', filename: 'msyh.ttf', path: 'msyh.ttf' }] as FontItem[];
  render(<FontsManageCard fonts={fonts} fontsDir="" settings={{}} save={save} onOpenFontsDir={vi.fn()} onRescanFonts={vi.fn()} />);
  const button = screen.getByRole('button', {name:'用于旁白 / 气泡外'});
  await waitFor(() => expect(button).toHaveProperty('disabled', false));
  fireEvent.click(button);
  expect(save).toHaveBeenCalledWith('typeset.narration_font_family', 'Microsoft YaHei');
});

it('识别下拉只含 OCR 模型，异常项不可选', () => {
  const select = vi.fn();
  const models = ['ocr', 'detector','ocr'].map((task, i) =>
    ({ task, id:String(i), name:'model'+i, weights_ready:i!==2, backend:'ort' })) as ModelPluginInfo[];
  render(<ModelsSection models={models} activeModels={{}} modelsDir="" onSelectActiveModel={select}
    onSaveHttpSecret={vi.fn()} onDeleteHttpSecret={vi.fn()} onRefresh={vi.fn()} onOpenDir={vi.fn()} />);
  const list = screen.getByLabelText('文字识别 · OCR') as HTMLSelectElement;
  expect(Array.from(list.options, o=>o.value)).toEqual(['','0','2']);
  expect(list.options[2].disabled).toBe(true);
  fireEvent.change(list,{target:{value:'0'}});
  expect(select).toHaveBeenCalledWith('ocr','0');
});

it('更换服务商清除密钥和发图权限，分类与实际地址匹配', () => {
  render(<ProviderAddForm existingProviders={[]} onSaveProvider={vi.fn()} onCancel={vi.fn()} vlmSendNote="" />);
  const secret = screen.getByPlaceholderText('API Key (可选)');
  for (const p of PROVIDER_PRESETS) {
    fireEvent.change(secret,{target:{value:'sample'}});
    fireEvent.click(screen.getByRole('button',{name:p.name}));
    expect(secret).toHaveProperty('value','');
    expect(screen.getByLabelText('接口地址')).toHaveProperty('value',p.base_url);
    expect(providerGroup(p.base_url)).toBe(p.group);
    expect(screen.getAllByRole('checkbox')[0]).toHaveProperty('checked',p.group==='本机服务');
  }
});

it('空 OCR 提取错误在术语对话框内可见，并使用所选供应商', async () => {
  vi.spyOn(api,'listGlossaryTerms').mockResolvedValue([]);
  const extract = vi.spyOn(api,'extractBookGlossary').mockRejectedValue('本书暂无 OCR 原文');
  render(<GlossaryModal open bookId="b" providerId="chosen" onClose={vi.fn()} onNotify={vi.fn()} />);
  fireEvent.click(screen.getByText('从已有 OCR 提取'));
  expect(await screen.findByText('本书暂无 OCR 原文')).toBeTruthy();
  expect(extract).toHaveBeenCalledWith('b','chosen');
});
