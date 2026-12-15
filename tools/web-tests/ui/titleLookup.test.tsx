import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { TitleButton } from '@/components/bookshelf/TitleButton';
import { api } from '@/lib/tauri';
import type { BookSummary, ProviderConfig } from '@/lib/types';

HTMLDialogElement.prototype.showModal = function () { this.open = true; };
HTMLDialogElement.prototype.close = function () { this.open = false; };
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it('Google 查名需主动点击，返回带来源的候选且不覆盖已有译名', async () => {
  vi.spyOn(api,'listProviders').mockResolvedValue([{
    provider_id:'g', model:'models/gemini-3.8-flash', name:'Gemini',
    base_url:'https://generativelanguage.googleapis.com/v1beta/openai',
  } as ProviderConfig]);
  vi.spyOn(api,'getSettingsMap').mockResolvedValue({'translation.active_provider_id':'g'});
  const suggest=vi.spyOn(api,'suggestBookTitle').mockResolvedValue([{
    title:'候选译名', original:'Title', evidence:{sources:[['来源','https://example.com/']],suggestions:[]},
  }]);
  render(<TitleButton books={[{id:'b',title:'Title',chinese_title:'旧名'} as BookSummary]} refresh={vi.fn()}/>);
  fireEvent.click(screen.getByText('中文译名'));
  const button=await screen.findByText('Gemini 联网查名');
  expect(suggest).not.toHaveBeenCalled();
  fireEvent.click(button);
  const input=screen.getByLabelText('译名 Title') as HTMLInputElement;
  const candidate=await screen.findByText('候选译名 · Title');
  expect(suggest).toHaveBeenCalledWith('b','Title','g',true);
  expect(screen.getByRole('link').getAttribute('href')).toBe('https://example.com/');
  expect(input.value).toBe('旧名');
  fireEvent.click(candidate);
  expect(input.value).toBe('候选译名');
});