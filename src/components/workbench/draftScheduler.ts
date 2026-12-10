export interface DraftScheduler {
  /** 草稿变了：安排一次延迟提交；输入法组合进行中只记下，不计时 */
  schedule: () => void;
  compositionStart: () => void;
  /** 组合结束：把组合期间的草稿当作一次修改重新调度 */
  compositionEnd: () => void;
  /** 取消还没到点的提交（提交、切框、卸载时用） */
  cancel: () => void;
  readonly composing: boolean;
}

/** 防抖保存的计时器，与界面框架无关。
 *  没有输入法保护时，拼音组合串只要停留超过防抖间隔就会被当成译文写进数据库 */
export function createDraftScheduler(
  commit: () => void,
  delayMs = 400,
  setTimer: (fn: () => void, ms: number) => number = (fn, ms) => window.setTimeout(fn, ms),
  clearTimer: (id: number) => void = (id) => window.clearTimeout(id),
): DraftScheduler {
  let timer: number | null = null;
  let composing = false;
  const cancel = () => {
    if (timer !== null) {
      clearTimer(timer);
      timer = null;
    }
  };
  const schedule = () => {
    cancel();
    if (composing) return;
    timer = setTimer(() => {
      timer = null;
      commit();
    }, delayMs);
  };
  return {
    schedule,
    compositionStart() {
      composing = true;
      cancel();
    },
    compositionEnd() {
      if (!composing) return;
      composing = false;
      schedule();
    },
    cancel,
    get composing() {
      return composing;
    },
  };
}
