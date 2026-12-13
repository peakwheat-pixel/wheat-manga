import { useImperativeHandle, useRef, useState, type Ref } from 'react';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import { assist, applySuggestions, unavailable, type Task, type Report } from '@/lib/translation';
import { api } from '@/lib/tauri';
import { parsePageRange } from '@/lib/pageRange';
import { currentActivity, setActivity } from '@/lib/workbenchActivity';
import type { useWorkbenchState } from './useWorkbenchState';

export interface AssistHandle { ocr: (id: string) => void }
export function TranslationAssist({ st, bookId, notify, ref }: {
  ref?: Ref<AssistHandle>;
  st: ReturnType<typeof useWorkbenchState>; bookId: string;
  notify: (kind: 'info' | 'error', text: string) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [scope, setScope] = useState('page');
  const [operation, setOperation] = useState<Task | 'apply'>();
  const busy = !!operation;
  const labels = {review:'校对已有译文',retry:'重试未完成的校对',fill:'补译漏翻内容',local_ocr:'本地识别',vision_ocr:'视觉纠错',apply:'保存修改'};
  const [report, setReport] = useState<Report>();
  const [error, setError] = useState('');
  const [picked, setPicked] = useState<string[]>([]);
  const p = st.providers.find(x => x.provider_id === st.providerId);
  const range = parsePageRange(st.pageRangeText, st.pages.length);
  const remote = !p || !!unavailable(p);
  useImperativeHandle(ref, () => ({
    ocr(id) {
      setScope('region');
      setReport(undefined);
      dialog.current?.showModal();
      void run('local_ocr', id);
    },
  }));
  const run = async (task: Task | 'apply', target?: string) => {
    if (currentActivity() || busy || !st.activePage) return;
    setOperation(task);
    setError('');
    let started = false;
    try {
      await st.flushInspector();
      if (currentActivity()) throw Error('请等待修改保存完成');
      started = true;
      setActivity('region');
      const before = st.capturePageSnapshot();
      if (task === 'apply' && report) {
        const count = await applySuggestions(report.changes.filter(x => picked.includes(x.id)));
        st.pushExternalHistory(before, 'external');
        notify('info', '已修改 ' + count + ' 个气泡');
        dialog.current?.close();
      } else if (task !== 'apply') {
        setReport(undefined);
        const pageIds = !target && scope === 'range' ? st.pages.filter(x => range.indices?.includes(x.page_index)).map(x => x.id)
          : [st.activePage.id];
        const result = await assist({expected: p, bookId, pageIds, regionId: target ?? (scope === 'region' ? st.selectedRegionIds[0] : null),
          task, providerId: st.providerId, templateId: st.templateId});
        setReport(result);
        setPicked(result.changes.filter(x => !x.manual && !x.ocr).map(x => x.id));
        if (task === 'fill' && result.saved) st.pushExternalHistory(before, 'external');
      }
    } catch (e) { setError(String(e)); }
    finally {
      if (started) {
        try { await st.loadBookPages(bookId); await st.loadRegions(st.activePage.id); }
        catch (e) { notify('error', String(e)); }
        setActivity(null);
      }
      setOperation(undefined);
    }
  };
  return <>
    {p?.vlm_enabled && p.capability === 'unknown' && <Button size="sm" variant="outline"
      title="只发送随机色块，不使用漫画，可能产生费用。回环服务会按保存的启动命令启动。"
      disabled={st.blocked || st.savingMode}
      onClick={() => {
        if (window.confirm('向 ' + p.model + ' 发送测试色块？不会发送漫画，可能产生费用。本机服务未运行时将按已保存的命令启动。')) void st.testVision();
      }}>{st.savingMode ? '处理中…' : '测试看图能力'}</Button>}
    <Button size="sm" variant="outline" disabled={st.blocked || st.savingMode}
      onClick={() => { setScope('page'); setReport(undefined); setError(''); dialog.current?.showModal(); }}>翻译辅助</Button>
    <dialog ref={dialog} aria-label="翻译辅助" onCancel={e => { if (busy) e.preventDefault(); }}
      className="m-auto max-h-[85vh] w-[640px] max-w-[95vw] space-y-4 overflow-auto rounded-xl bg-[var(--surface)] p-5 text-sm text-[var(--ink)]">
      <div className="flex items-center justify-between"><strong>翻译辅助</strong>
        <Button size="sm" disabled={busy} onClick={() => dialog.current?.close()}>关闭</Button></div>
      <Select aria-label="处理范围" value={scope} disabled={busy} onChange={e => { setScope(e.target.value); setReport(undefined); }}>
        <option value="page">当前页</option>
        <option value="region" disabled={st.selectedRegionIds.length !== 1}>当前选中气泡（单框）</option>
        <option value="range" disabled={!range.indices}>指定页码 · {range.indices ? st.pageRangeText : '先在工具栏填写'}</option>
      </Select>
      <p className="break-all text-xs">本地 OCR 不发图。{p ? p.model + ' · ' + (unavailable(p) || (p.mode?.startsWith('vision') ? '校对、视觉纠错和补译均发送预览图' : '校对和补译不发图，视觉纠错不可用')) : '请选择翻译模型'}。
        校对和视觉纠错每批一轮，补译每批{p?.mode?.endsWith('review') ? '两' : '一'}轮。分段、重试可能增加用量。</p>
      <fieldset disabled={busy} className="flex flex-wrap gap-2">
        <Button disabled={remote} onClick={() => void run('review')}>仅校对已有译文</Button>
        <Button disabled={remote} onClick={() => void run('retry')}>仅重试校对</Button>
        <Button disabled={remote} onClick={() => void run('fill')}>智能补译漏翻内容</Button>
      </fieldset>
      <p className="text-xs">补译直接保存。重新识别并纠正 OCR 只修改经确认的原文，已有译文可能需要重译。</p>
      <fieldset disabled={busy} className="flex flex-wrap gap-2">
        <Button onClick={() => void run('local_ocr')}>重新运行本地 OCR</Button>
        <Button disabled={remote || !p?.mode?.startsWith('vision')} onClick={() => void run('vision_ocr')}>视觉辅助纠正 OCR</Button>
      </fieldset>
      {operation && <p role="status">正在{labels[operation]}… {operation !== 'apply' &&
        <button onClick={() => void api.cancelPipeline().catch(e => setError(String(e)))}>停止</button>}</p>}
      {error && <p role="alert" className="text-[var(--danger)]">{error}</p>}
      {report && <div className="space-y-2">
        {report.warning && <p role="alert">{report.warning}</p>}
        <p role="status">处理 {report.processed} 个 · 跳过 {report.skipped} 个 · 失败 {report.failed} 个 · 已保存初稿或译文 {report.saved} 个</p>
        {report.changes.map(x => <label className="block break-all border-t border-[var(--border)] py-2" key={x.id}>
          <input type="checkbox" checked={picked.includes(x.id)} onChange={e => setPicked(e.target.checked ? [...picked,x.id] : picked.filter(id => id !== x.id))} />
          第 {x.page} 页 {x.manual && '· 人工编辑'} {x.before || '（空）'} → <strong>{x.after}</strong>
        </label>)}
        {!!report.changes.length && <Button disabled={!picked.length || busy} onClick={() => void run('apply')}>确认应用所选建议（{picked.length}）</Button>}
      </div>}
    </dialog>
  </>;
}
