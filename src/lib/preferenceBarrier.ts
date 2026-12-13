// 跨页面共享。恢复必须在调用当刻封闭队列，避免旧库的意图写入新库。
let tail = Promise.resolve();
let restoring = false;

export function queuePreference<T>(write: () => Promise<T>): Promise<T> {
  if (restoring) return Promise.reject(new Error('备份恢复中，请完成后重新修改设置'));
  const result = tail.then(write);
  tail = result.then(() => undefined, () => undefined);
  return result;
}

export async function afterPreferences<T>(read: () => Promise<T>): Promise<T> {
  // 排队期间若又开始恢复，等到最新一轮写入结束。
  for (;;) {
    const pending = tail;
    await pending;
    if (pending === tail) return read();
  }
}

export function restoreAfterPreferences<T>(restore: () => Promise<T>): Promise<T> {
  if (restoring) return Promise.reject(new Error('已在恢复备份，请勿重复操作'));
  restoring = true;
  const result = tail.then(restore).finally(() => { restoring = false; });
  tail = result.then(() => undefined, () => undefined);
  return result;
}
