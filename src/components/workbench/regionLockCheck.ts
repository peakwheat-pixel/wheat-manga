import type { RegionItem } from '@/lib/types';

type LockableRegion = Pick<RegionItem, 'id' | 'translation_locked' | 'inpaint_locked' | 'region_locked'>;

/** 所选气泡里是否有任一加过锁（译锁 / 擦锁 / 框锁）。删除与合并的各入口、按钮禁用状态共用这一判断 */
export function selectionHasLockedRegion(regions: LockableRegion[], ids: string[]): boolean {
  const picked = new Set(ids);
  return regions.some((r) => picked.has(r.id) && (r.translation_locked || r.inpaint_locked || r.region_locked));
}
