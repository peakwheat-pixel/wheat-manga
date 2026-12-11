// 单框属性面板可以把修改应用到保存队列里的最新气泡行（N27）。
import type { RegionItem } from '@/lib/types';

export type RegionUpdate = (region: RegionItem, apply?: (latest: RegionItem) => RegionItem) => Promise<void> | void;

/** 在 base 上叠加「首次精修」的默认样式与本次字段，得到要提交的整行 */
export function composeRegionPatch(
  base: RegionItem,
  baseline: Partial<RegionItem>,
  fields: Partial<RegionItem>,
): RegionItem {
  return { ...base, ...baseline, manual_edited: true, ...fields };
}
