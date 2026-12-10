export interface MessageThrottle {
  /** 密集到达的消息：最多每 `intervalMs` 送达一次，只送最新的一条 */
  push: (message: string) => void;
  /** 必须立即送达的消息（结束事件），顺带取消还没送达的那一条 */
  pushNow: (message: string) => void;
  dispose: () => void;
}

/** 把密集的消息更新按固定间隔落到界面上，与运行环境无关：定时器由调用方注入 */
export function createMessageThrottle(
  deliver: (message: string) => void,
  intervalMs: number,
  setTimer: (fn: () => void, ms: number) => number,
  clearTimer: (id: number) => void,
): MessageThrottle {
  let latest: string | null = null;
  let timer: number | null = null;
  const cancel = () => {
    if (timer !== null) {
      clearTimer(timer);
      timer = null;
    }
  };
  return {
    push(message) {
      latest = message;
      if (timer !== null) return;
      timer = setTimer(() => {
        timer = null;
        const pending = latest;
        latest = null;
        if (pending !== null) deliver(pending);
      }, intervalMs);
    },
    pushNow(message) {
      cancel();
      latest = null;
      deliver(message);
    },
    dispose() {
      cancel();
      latest = null;
    },
  };
}
