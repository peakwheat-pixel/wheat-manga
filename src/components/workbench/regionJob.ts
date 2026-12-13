import { currentActivity, setActivity, whenIdle } from '../../lib/workbenchActivity.ts';
import type { HistoryKind, Snapshot } from '@/components/workbench/pageHistoryStore';

/** 单框任务的类型：重擦是底图像素操作，OCR 与重译是文本变更 */
export type RegionJobKind = Exclude<HistoryKind, 'edit'>;

/** 某一页在「后端整体变更」之前的样子 */
export interface PageSnapshot extends Snapshot {
  pageId: string;
}

export interface RegionJobDeps {
  blocked: boolean;
  setBusy: (regionId: string | null) => void;
  /** 变更开始前取当前页的快照 */
  capture: () => PageSnapshot | null;
  /** 变更成功后调用：把变更前的快照作为一步入栈 */
  onDone: (before: PageSnapshot | null, kind: RegionJobKind) => void;
  reload: () => Promise<void>;
  notify: (kind: 'info' | 'error', text: string) => void;
}

/**
 * 单框任务（重擦、OCR、重译）。这类操作会更新页面的版本号，旧快照的版本校验必然失败，
 * 原先因此清空整页的撤销历史；现在改为把变更前的快照作为一步入栈，此前的精修仍可撤销
 */
export async function runRegionJob(
  regionId: string,
  kind: RegionJobKind,
  run: () => Promise<unknown>,
  doneText: string,
  deps: RegionJobDeps,
): Promise<void> {
  await whenIdle();
  if (deps.blocked || currentActivity()) return;
  setActivity('region');
  deps.setBusy(regionId);
  let beforeJob: PageSnapshot | null = null;
  try {
    beforeJob = deps.capture();
    await run();
    deps.onDone(beforeJob, kind);
    await deps.reload();
    deps.notify('info', doneText);
  } catch (err) {
    if (String(err).includes('已保留初稿')) {
      deps.onDone(beforeJob, kind);
      await deps.reload();
    }
    deps.notify('error', String(err));
  } finally {
    setActivity(null);
    deps.setBusy(null);
  }
}
