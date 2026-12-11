const pending = new Map<string, Set<Promise<void>>>();

/** 路由离开后，等待该书阅读器中已经排队的保存。 */
export function trackReadingSave(bookId: string, write: Promise<void>): Promise<void> {
  const writes = pending.get(bookId) ?? new Set<Promise<void>>();
  writes.add(write);
  pending.set(bookId, writes);
  const finished = () => {
    writes.delete(write);
    if (writes.size === 0 && pending.get(bookId) === writes) pending.delete(bookId);
  };
  void write.then(finished, finished);
  return write;
}

export async function waitForReadingSaves(bookId: string): Promise<void> {
  for (let writes = pending.get(bookId); writes; writes = pending.get(bookId)) {
    await Promise.allSettled(writes);
  }
}
