import type { PageItem, RegionItem } from './types';
import {
  parseTextExchange,
  type ParsedTextPage,
  type ParsedTextRegion,
  type TextExchangeParseResult,
} from './textExchangeParse.ts';

export { parseTextExchange, type ParsedTextPage, type ParsedTextRegion, type TextExchangeParseResult };

export interface TextImportPlan {
  totalParsedRegions: number;
  willUpdateCount: number;
  lockedSkippedCount: number;
  unmatchedCount: number;
  unchangedCount: number;
  unmatchedSamples: string[];
  pageUpdates: Map<string, Map<string, string>>;
}

function pageFilename(relPath: string, pageIndex: number): string {
  const parts = relPath.replaceAll('\\', '/').split('/').filter(Boolean);
  return parts[parts.length - 1] ?? `page_${String(pageIndex + 1).padStart(3, '0')}`;
}

export function exportBookToJson(
  bookTitle: string,
  pages: PageItem[],
  regionsByPage: Map<string, RegionItem[]>,
): string {
  const payload = {
    format: 'wheat-translator-text-v1',
    book_title: bookTitle,
    exported_at: new Date().toISOString(),
    pages: pages.map((p) => {
      const regions = [...(regionsByPage.get(p.id) ?? [])].sort((a, b) => a.sort_order - b.sort_order);
      return {
        page_index: p.page_index,
        page_number: p.page_index + 1,
        filename: pageFilename(p.rel_path, p.page_index),
        rel_path: p.rel_path,
        width: p.width,
        height: p.height,
        regions: regions.map((r, idx) => ({
          index: idx + 1,
          region_id: r.id,
          bbox: [
            Number(r.bbox_x.toFixed(6)),
            Number(r.bbox_y.toFixed(6)),
            Number(r.bbox_w.toFixed(6)),
            Number(r.bbox_h.toFixed(6)),
          ],
          source_text: r.source_text,
          translated_text: r.translated_text,
        })),
      };
    }),
  };
  return `${JSON.stringify(payload, null, 2)}\n`;
}

export function exportBookToLabelPlus(
  bookTitle: string,
  pages: PageItem[],
  regionsByPage: Map<string, RegionItem[]>,
): string {
  const lines: string[] = ['1,0', '-', `框内\n框外\n# wheat-translator 校对文本导出 · ${bookTitle}`, ''];
  for (const p of pages) {
    lines.push(`>>>>>>>>[${pageFilename(p.rel_path, p.page_index)}]<<<<<<<<`);
    lines.push(`# page: ${p.page_index + 1} | path: ${p.rel_path}`);
    const regions = [...(regionsByPage.get(p.id) ?? [])].sort((a, b) => a.sort_order - b.sort_order);
    regions.forEach((r, idx) => {
      const cx = (r.bbox_x + r.bbox_w / 2).toFixed(4);
      const cy = (r.bbox_y + r.bbox_h / 2).toFixed(4);
      lines.push(`----------------[${idx + 1}]----------------[${cx},${cy},${r.in_bubble ? 1 : 2}]`);
      lines.push(`# id: ${r.id} | bbox: ${r.bbox_x.toFixed(4)},${r.bbox_y.toFixed(4)},${r.bbox_w.toFixed(4)},${r.bbox_h.toFixed(4)}`);
      if (r.source_text.trim()) lines.push(`# src: ${r.source_text.replace(/\r?\n/g, ' ⏎ ')}`);
      lines.push(r.translated_text.replaceAll('\r\n', '\n'));
      lines.push('');
    });
  }
  return `${lines.join('\n').trimEnd()}\n`;
}

function matchPage(pages: PageItem[], parsed: ParsedTextPage): PageItem | null {
  if (parsed.rel_path) {
    const byRel = pages.find((p) => p.rel_path === parsed.rel_path);
    if (byRel) return byRel;
  }
  if (typeof parsed.page_index === 'number') {
    const byIdx = pages.find((p) => p.page_index === parsed.page_index);
    if (byIdx) return byIdx;
  }
  if (parsed.filename) {
    const lower = parsed.filename.toLowerCase();
    const byFile = pages.find((p) => pageFilename(p.rel_path, p.page_index).toLowerCase() === lower);
    if (byFile) return byFile;
  }
  return null;
}

function matchRegion(sortedRegions: RegionItem[], item: ParsedTextRegion, used: Set<string>): RegionItem | null {
  if (item.region_id) {
    const byId = sortedRegions.find((r) => r.id === item.region_id && !used.has(r.id));
    if (byId) return byId;
  }
  if (typeof item.index === 'number' && item.index >= 1 && item.index <= sortedRegions.length) {
    const byOrder = sortedRegions[item.index - 1];
    if (byOrder && !used.has(byOrder.id)) return byOrder;
  }
  const center = item.center ?? (item.bbox ? [item.bbox[0] + item.bbox[2] / 2, item.bbox[1] + item.bbox[3] / 2] : null);
  if (center) {
    let best: RegionItem | null = null;
    let bestDist = 0.08 * 0.08;
    for (const r of sortedRegions) {
      if (used.has(r.id)) continue;
      const dx = r.bbox_x + r.bbox_w / 2 - center[0];
      const dy = r.bbox_y + r.bbox_h / 2 - center[1];
      const d = dx * dx + dy * dy;
      if (d < bestDist) {
        bestDist = d;
        best = r;
      }
    }
    return best;
  }
  return null;
}

export function planTextImport(
  pages: PageItem[],
  regionsByPage: Map<string, RegionItem[]>,
  parsedPages: ParsedTextPage[],
): TextImportPlan {
  let totalParsedRegions = 0;
  let willUpdateCount = 0;
  let lockedSkippedCount = 0;
  let unmatchedCount = 0;
  let unchangedCount = 0;
  const unmatchedSamples: string[] = [];
  const pageUpdates = new Map<string, Map<string, string>>();

  for (const pp of parsedPages) {
    totalParsedRegions += pp.regions.length;
    const page = matchPage(pages, pp);
    if (!page) {
      unmatchedCount += pp.regions.length;
      if (unmatchedSamples.length < 5) {
        unmatchedSamples.push(`未匹配页面: ${pp.filename ?? pp.rel_path ?? `第 ${(pp.page_index ?? 0) + 1} 页`}`);
      }
      continue;
    }
    const sorted = [...(regionsByPage.get(page.id) ?? [])].sort((a, b) => a.sort_order - b.sort_order);
    const used = new Set<string>();
    for (const item of pp.regions) {
      const target = matchRegion(sorted, item, used);
      if (!target) {
        unmatchedCount += 1;
        if (unmatchedSamples.length < 5) unmatchedSamples.push(`第 ${page.page_index + 1} 页 框#${item.index ?? '?'} 未找到对应气泡`);
        continue;
      }
      used.add(target.id);
      if (target.translated_text === item.translated_text) { unchangedCount += 1; continue; }
      if (page.page_locked || target.translation_locked) { lockedSkippedCount += 1; continue; }
      let pMap = pageUpdates.get(page.id);
      if (!pMap) { pMap = new Map<string, string>(); pageUpdates.set(page.id, pMap); }
      pMap.set(target.id, item.translated_text);
      willUpdateCount += 1;
    }
  }

  return { totalParsedRegions, willUpdateCount, lockedSkippedCount, unmatchedCount, unchangedCount, unmatchedSamples, pageUpdates };
}
