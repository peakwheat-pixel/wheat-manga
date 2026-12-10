import type { RegionItem } from '@/lib/types';
import { resolveEffectiveBoxPx, type TypesetPolicy } from '../../lib/typesetPolicy.ts';

type Box = [number, number, number, number];

/** 画布上某个气泡框的可点范围（归一化坐标）：设了气泡框偏移就是等效包围盒，否则是原始框。
 *  渲染框、左键点选、右键菜单共用这一个矩形，三者的命中才一致 */
export function regionHitBoxNorm(r: RegionItem, natW: number, natH: number, policy: TypesetPolicy): Box {
  const raw: Box = [r.bbox_x, r.bbox_y, r.bbox_w, r.bbox_h];
  if (r.region_locked || !policy.boxPaddingPx || natW <= 0 || natH <= 0) return raw;
  const eff = resolveEffectiveBoxPx(r, natW, natH, policy);
  return [eff.bx / natW, eff.by / natH, eff.bw / natW, eff.bh / natH];
}

/** 归一化坐标 (nx, ny) 处最上层的气泡框；没有框覆盖该点时返回 null */
export function hitRegionAt(
  regions: RegionItem[],
  nx: number,
  ny: number,
  natW: number,
  natH: number,
  policy: TypesetPolicy,
): RegionItem | null {
  // 后渲染的框盖在上面，鼠标点到的是最上层那个：从后往前找
  for (let i = regions.length - 1; i >= 0; i--) {
    const [x, y, w, h] = regionHitBoxNorm(regions[i], natW, natH, policy);
    if (nx >= x && nx <= x + w && ny >= y && ny <= y + h) return regions[i];
  }
  return null;
}
