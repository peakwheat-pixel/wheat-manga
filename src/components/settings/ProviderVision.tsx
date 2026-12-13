import { useState } from 'react';
import { changeTranslation, type Capability } from '@/lib/translation';
import { invoke } from '@tauri-apps/api/core';
import type { ProviderConfig } from '@/lib/types';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { TranslationModeSelect } from '@/components/workbench/TranslationModeSelect';

export function ProviderVision({p, dirty, update, notify}: {
  p: ProviderConfig; dirty: boolean; update: (list: ProviderConfig[]) => void;
  notify: (kind: 'info' | 'error', message: string) => void;
}) {
  const [busy, setBusy] = useState('');
  const save = async (patch: Parameters<typeof changeTranslation>[1], command = 'translation_preference') => {
    setBusy(command);
    try {
      await changeTranslation(p, patch, update, command);
      notify('info', command === 'test_vision' ? '已通过随机色块测试，漫画图片授权未改变' : '已保存翻译设置');
    } catch (e) { notify('error', String(e)); }
    finally { setBusy(''); }
  };
  return <div className="flex flex-wrap items-center gap-1.5 text-xs">
    <span>模型能力</span>
    <Select className="h-7 max-w-48 text-xs" aria-label="模型能力" disabled={dirty || !!busy}
      value={p.capability ?? 'unknown'} onChange={e => void save({ capability: e.target.value as Capability })}>
      <option value="unknown">尚未验证</option>
      <option value="text_only">仅文字（用户指定）</option>
      <option value="vision">文字和图片（用户指定，未实测）</option>
      {p.capability === 'verified' && <option disabled value="verified">已验证支持图片</option>}
    </Select>
    <TranslationModeSelect provider={p} disabled={dirty || !!busy} onChange={mode => void save({mode})} />
    {busy === 'test_vision' ?
      <Button size="sm" onClick={() => void invoke('cancel_vision_test').catch(e => notify('error', String(e)))}>正在启动或验证 · 取消测试</Button> :
      <Button size="sm" variant="outline" disabled={dirty || !!busy} title="仅发送随机色块，不使用漫画"
        onClick={() => void save({}, 'test_vision')}>测试看图能力</Button>}
    {p.vlm_enabled && <Button size="sm" variant="outline" disabled={dirty || !!busy}
      onClick={() => void save({}, 'revoke_images')}>立即撤销发图</Button>}
    <span className="text-[var(--ink-muted)]">{dirty ? '先保存修改，再设置能力和方式' : '测试只发随机色块，可能产生费用'}</span>
  </div>;
}
