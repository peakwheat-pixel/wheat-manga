import { useSyncExternalStore } from 'react';

type Activity = 'pipeline' | 'saving' | 'region' | null;
/** 界面上可见的活动：整卷导出不占用 `activity` 槽位，单独计数后合并进来 */
type VisibleActivity = Activity | 'exporting';
let activity: Activity = null;
// 整卷导出弹窗可能同时开着多个（书架 / 工作台 / 阅读器各一个），所以用计数；
// 也不占用 activity 槽位，免得被同时进行的保存结束时清掉
let exporting = 0;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function snapshot(): VisibleActivity {
  return activity ?? (exporting > 0 ? 'exporting' : null);
}

export function useActivity() {
  return useSyncExternalStore(subscribe, snapshot);
}

export function currentActivity() { return snapshot(); }

export function setActivity(next: Activity) {
  activity = next;
  listeners.forEach((notify) => notify());
}

/** 标记整卷导出进行中。后端的导出会话持有全局锁，弹窗被切走后没人收尾，所以切页要被拦住 */
export function setExporting(active: boolean) {
  exporting = Math.max(0, exporting + (active ? 1 : -1));
  listeners.forEach((notify) => notify());
}

/** 等当前活动结束。属性输入框失焦会先触发一次保存，紧随其后到达的按钮点击必须排在它后面，而不是被丢弃 */
export function whenIdle(): Promise<void> {
  if (activity === null) return Promise.resolve();
  return new Promise((resolve) => {
    const unsubscribe = subscribe(() => {
      if (activity === null) {
        unsubscribe();
        resolve();
      }
    });
  });
}
