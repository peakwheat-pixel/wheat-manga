import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { TranslationModeSelect, summary } from '@/components/workbench/TranslationModeSelect';
import { TranslationAssist } from '@/components/workbench/TranslationAssist';
import { changeTranslation, unavailable } from '@/lib/translation';
import type { ProviderConfig } from '@/lib/types';
import type { ComponentProps } from 'react';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({invoke}));
vi.mock('@/lib/tauri', () => ({api:{cancelPipeline:vi.fn()}}));
const p:ProviderConfig = {provider_id:'demo', model:'model', name:'demo', base_url:'https://example.org/v1',
  mode:'text', vlm_enabled:true, capability:'verified', has_secret:false,disable_thinking:false};
beforeAll(() => {
  HTMLElement.prototype.hidePopover = vi.fn();
  HTMLDialogElement.prototype.showModal = function () {this.open = true;};
});
afterEach(() => { cleanup(); invoke.mockReset(); });

it('四种方式与授权和能力联动，选择后恢复焦点', () => {
  const change = vi.fn();
  const view = (provider:ProviderConfig) => <TranslationModeSelect provider={provider} disabled={false} onChange={change}/>;
  const {rerender} = render(view({...p,capability:'unknown'}));
  fireEvent.click(screen.getByLabelText('翻译方式'));
  // jsdom 尚未实现 popover 的原生展示行为。
  const menu = screen.getByRole('menu', {hidden:true});
  if (!menu.showPopover) menu.removeAttribute('popover');
  const items = screen.getAllByRole('menuitemradio');
  expect(items).toHaveLength(4);
  expect(items[2].textContent).toContain('测试看图能力');
  rerender(view({...p,capability:'text_only'}));
  expect(items[3].textContent).toContain('仅支持文字');
  rerender(view({...p,vlm_enabled:false}));
  expect(items[2].textContent).toContain('未授权');
  fireEvent.click(items[2]);
  expect(change).not.toHaveBeenCalled();
  rerender(view(p));
  fireEvent.keyDown(items[0],{key:'End'});
  expect(document.activeElement).toBe(items[3]);
  fireEvent.click(items[3]);
  expect(change).toHaveBeenCalledWith('vision_review');
  expect(document.activeElement).toBe(screen.getByLabelText('翻译方式'));
  expect(summary(p)).toContain('不发送图片');
  expect(summary({...p,mode:'vision_review'})).toContain('两轮发图');
  expect(unavailable({...p,mode:'vision',capability:'text_only'})).toContain('仅支持文字');
});

it('偏好写入串行，失败时保留后端已确认的选择', async () => {
  let current = p;
  const update = ([next]:ProviderConfig[]) => {current = next;};
  invoke.mockResolvedValueOnce([{...p,mode:'vision'}]).mockRejectedValueOnce(Error('保存失败'));
  const a = changeTranslation(p,{mode:'vision'},update);
  const b = changeTranslation(p,{mode:'text_review'},update);
  await a;
  await expect(b).rejects.toThrow('保存失败');
  expect(current.mode).toBe('vision');
  expect(invoke.mock.calls.map(call => call[1].mode)).toEqual(['vision','text_review']);
});

it.each([['仅校对已有译文','review'],['智能补译漏翻内容','fill'],['重新运行本地 OCR','local_ocr'],
  ['视觉辅助纠正 OCR','vision_ocr'],['仅重试校对','retry']])('翻译辅助调用 IPC %s',async (label,task)=>{
  const st = {providers:[{...p,mode:'vision'}],providerId:'demo',templateId:'t',pages:[{id:'a',page_index:0}],
    pageRangeText:'',activePage:{id:'a'},selectedRegionIds:['b'],flushInspector:vi.fn(),capturePageSnapshot:vi.fn(),
    loadBookPages:vi.fn(),loadRegions:vi.fn()} as unknown as ComponentProps<typeof TranslationAssist>['st'];
  invoke.mockResolvedValue({processed:1,skipped:0,failed:0,saved:0,changes:[]});
  render(<TranslationAssist st={st} bookId="book" notify={vi.fn()}/>);
  fireEvent.click(screen.getByRole('button', {name:'翻译辅助'}));
  fireEvent.change(screen.getByLabelText('处理范围'),{target:{value:'region'}});
  fireEvent.click(screen.getByText(label));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('translation_assist',
    {expected: st.providers[0],task,bookId:'book',pageIds:['a'],regionId:'b',providerId:'demo',templateId:'t'}));
  await screen.findByText(/处理 1 个/);
});

it('工作台提供未验证模型的测试入口，取消不会发出请求，验证后隐藏', () => {
  const testVision = vi.fn();
  const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true);
  const view = (capability:ProviderConfig['capability']) => {
    const st = {providers:[{...p,capability}],providerId:'demo',pages:[],pageRangeText:'',selectedRegionIds:[],testVision} as unknown as ComponentProps<typeof TranslationAssist>['st'];
    return <TranslationAssist st={st} bookId="book" notify={vi.fn()}/>;
  };
  try {
    const {rerender}=render(view('unknown'));
    fireEvent.click(screen.getByText('测试看图能力'));
    expect(testVision).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('测试看图能力'));
    expect(testVision).toHaveBeenCalledTimes(1);
    rerender(view('verified'));
    expect(screen.queryByText('测试看图能力')).toBeNull();
  } finally {confirm.mockRestore();}
});
