/**
 * 把并发触发的保存串行化：同一时刻只有一个保存在途，排队期间只保留最新的一次，
 * 且每次发起时才读取最新值，先发后至的旧快照不会覆盖新进度。
 */
export function createSerializedSaver<T>(
  save: (value: T) => Promise<void>,
  onError: (err: unknown) => void,
): { request: (getLatest: () => T) => Promise<void> } {
  let pending = false;
  let getLatest: (() => T) | null = null;
  let draining: Promise<void> | null = null;
  const request = (latest: () => T): Promise<void> => {
    pending = true;
    getLatest = latest;
    if (!draining) {
      draining = (async () => {
        try {
          while (pending) {
            pending = false;
            try {
              await save(getLatest!());
            } catch (err) {
              onError(err);
            }
          }
        } finally {
          draining = null;
        }
      })();
    }
    return draining;
  };
  return { request };
}
