import { useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { PipelineProgressEvent } from './types';
import { currentActivity, whenIdle } from './workbenchActivity';
import { afterPreferences } from './preferenceBarrier';

let flushDraft: (() => Promise<void>) | undefined;

export function useDesktopDraft(flush: () => Promise<void>) {
  useEffect(() => {
    flushDraft = flush;
    return () => { if (flushDraft === flush) flushDraft = undefined; };
  }, [flush]);
}

export async function prepareQuit(holder: string | null) {
  // 保存会暂时盖住同时进行的导出。等保存结束后再决定是否需要确认和取消。
  const saving = currentActivity() === 'saving';
  if (saving) await whenIdle();
  const activity = currentActivity();
  if (activity || (holder && !saving)) {
    const label = activity === 'exporting' ? '导出' : holder || '翻译或精修';
    if (!window.confirm('正在执行「' + label + '」。确定停止任务并退出软件吗？已保存的进度将保留，未完成的导出会取消。')) return false;
  }
  if (activity === 'exporting' || holder === '导出') window.dispatchEvent(new Event('desktop:stop-export'));
  if (activity === 'pipeline' || activity === 'region' || holder) await invoke('cancel_pipeline');
  await flushDraft?.();
  await afterPreferences(async () => undefined);
  return true;
}

export function useDesktop(notify: (kind: 'error' | 'info', message: string) => void) {
  useEffect(() => {
    if (!('__TAURI_INTERNALS__' in window)) return;
    let last: PipelineProgressEvent | undefined;
    const subscriptions = [
      listen<PipelineProgressEvent>('pipeline:progress', event => { last = event.payload; }),
      listen('desktop:progress', () => {
        const prefix = currentActivity() === 'pipeline' ? '翻译进度' : '最近一次任务';
        window.alert(last ? prefix + '（' + last.page_index + ' / ' + last.total_pages + '）\n' + last.message
          : currentActivity() === 'pipeline' ? '正在准备翻译…' : '本次启动后暂无翻译进度。');
      }),
      listen<string | null>('desktop:quit', async event => {
        try {
          await invoke('finish_quit', { proceed: null });
          const proceed = await prepareQuit(event.payload);
          await invoke('finish_quit', { proceed });
        } catch (err) {
          notify('error', '退出未完成，' + String(err));
          await invoke('finish_quit', { proceed: false });
        }
      }),
    ];
    const pending = Promise.all(subscriptions).catch(error => {
      notify('error', '托盘事件注册失败，' + String(error));
      return [];
    });
    return () => { void pending.then(list => list.forEach(fn => fn())); };
  }, [notify]);
}
