import type { RegionItem } from '@/lib/types';

export type DrainOutcome = 'saved' | 'skipped';

export interface DrainFailure<T> {
  item: T;
  error: unknown;
}

/**
 * 把排队的修改逐条提交，每条只尝试一次。
 * 只移除「保存成功」与「已无处可写」的条目；保存失败的条目放回队列，等下一次编辑时重试，
 * 这样某一条失败（例如版本冲突）不会连带丢掉其余未保存的修改。
 * 保存还没返回时到达的修改（新入队的，或替换了旧草稿的）在同一次排空里接着提交：
 * 一轮只遍历开始时的快照，排完一轮后队列里若还有不是「刚失败放回」的条目，就再来一轮
 */
export async function drainQueue<T>(
  queue: Map<string, T>,
  attempt: (item: T) => Promise<DrainOutcome>,
): Promise<Array<DrainFailure<T>>> {
  const failures: Array<DrainFailure<T>> = [];
  let batch = Array.from(queue.entries());
  while (batch.length > 0) {
    for (const [key, item] of batch) {
      // 等待前一条保存期间这条已被更新的草稿替换：不提交旧草稿，新草稿放进下一轮
      if (queue.get(key) !== item) continue;
      queue.delete(key);
      try {
        await attempt(item);
      } catch (error) {
        if (!queue.has(key)) queue.set(key, item);
        failures.push({ item, error });
      }
    }
    // 刚失败放回的条目不再重试：同一次排空里反复失败会变成死循环
    const justFailed = new Set(failures.map(({ item }) => item));
    batch = Array.from(queue.entries()).filter(([, item]) => !justFailed.has(item));
  }
  return failures;
}

/** 提示里用来指认气泡：页内序号加原文开头 */
export function regionLabel(regions: RegionItem[], regionId: string, sourceText: string): string {
  const index = regions.findIndex((r) => r.id === regionId);
  const head = sourceText.replace(/\s+/g, ' ').slice(0, 10);
  const ordinal = index >= 0 ? `气泡 #${index + 1}` : '气泡';
  return head ? `${ordinal}「${head}」` : ordinal;
}
