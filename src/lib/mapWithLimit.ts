/** 并发读取的通用工具：逐项调用并保持顺序，同时进行的个数不超过 limit。
 *  任何一项失败都会让整体失败（与 `Promise.all` 一致），已经发出的其余请求会继续跑完 */
export async function mapWithLimit<T, R>(
  items: readonly T[],
  limit: number,
  load: (item: T, index: number) => Promise<R>,
): Promise<R[]> {
  const results: R[] = new Array(items.length);
  let next = 0;
  const workerCount = Math.max(1, Math.min(limit, items.length));
  const workers = Array.from({ length: workerCount }, async () => {
    while (next < items.length) {
      const index = next;
      next += 1;
      results[index] = await load(items[index], index);
    }
  });
  await Promise.all(workers);
  return results;
}
