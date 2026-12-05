import { useSyncExternalStore } from 'react';

type Activity = 'pipeline' | 'saving' | 'region' | null;
let activity: Activity = null;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useActivity() {
  return useSyncExternalStore(subscribe, () => activity);
}

export function currentActivity() { return activity; }

export function setActivity(next: Activity) {
  activity = next;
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
