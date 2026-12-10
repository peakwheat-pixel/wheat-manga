/**
 * 「只认最新一次」的请求门卫：任务回来时如果已有更新的任务发起，本次结果视为过期响应并丢弃。
 * 用来防止快速切换时先发后至的旧请求覆盖新数据。
 */
export type LatestResult<T> = { ok: true; value: T } | { ok: false; error: unknown } | null;

export function createLatestRunner() {
  let seq = 0;
  return async function runLatest<T>(task: () => Promise<T>): Promise<LatestResult<T>> {
    const mine = ++seq;
    let result: Exclude<LatestResult<T>, null>;
    try {
      result = { ok: true, value: await task() };
    } catch (error) {
      result = { ok: false, error };
    }
    return mine === seq ? result : null;
  };
}
