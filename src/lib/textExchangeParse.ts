export interface ParsedTextRegion {
  index?: number;
  region_id?: string;
  bbox?: [number, number, number, number];
  center?: [number, number];
  source_text?: string;
  translated_text: string;
}

export interface ParsedTextPage {
  page_index?: number;
  filename?: string;
  rel_path?: string;
  regions: ParsedTextRegion[];
}

export interface TextExchangeParseResult {
  format: 'json' | 'labelplus';
  pages: ParsedTextPage[];
}

const asStr = (v: unknown): string | undefined => (typeof v === 'string' ? v : undefined);
const asNum = (v: unknown): number | undefined =>
  typeof v === 'number' && Number.isFinite(v) ? v : undefined;

function parseBboxTuple(v: unknown): [number, number, number, number] | undefined {
  if (!Array.isArray(v) || v.length !== 4) return undefined;
  const nums = v.map((x) => Number(x));
  return nums.every((n) => Number.isFinite(n)) ? [nums[0], nums[1], nums[2], nums[3]] : undefined;
}

function parseJsonExchange(raw: string): TextExchangeParseResult {
  const data = JSON.parse(raw) as unknown;
  const pageList = Array.isArray(data)
    ? data
    : (data && typeof data === 'object' && Array.isArray((data as { pages?: unknown[] }).pages))
      ? (data as { pages: unknown[] }).pages
      : null;
  if (!pageList) throw new Error('JSON 缺少 pages 数组');

  const pages: ParsedTextPage[] = pageList.map((entry) => {
    const obj = (entry && typeof entry === 'object' ? entry : {}) as Record<string, unknown>;
    const pageIdx = asNum(obj.page_index)
      ?? (asNum(obj.page_number) !== undefined ? Number(obj.page_number) - 1 : undefined);
    const regsRaw = Array.isArray(obj.regions)
      ? obj.regions
      : Array.isArray(obj.bubbles)
        ? obj.bubbles
        : Array.isArray(obj.items)
          ? obj.items
          : [];
    const regions: ParsedTextRegion[] = regsRaw.map((item, i) => {
      const r = (item && typeof item === 'object' ? item : {}) as Record<string, unknown>;
      return {
        index: asNum(r.index) ?? asNum(r.id_index) ?? i + 1,
        region_id: asStr(r.region_id) ?? asStr(r.id),
        bbox: parseBboxTuple(r.bbox),
        source_text: asStr(r.source_text) ?? asStr(r.source) ?? asStr(r.original),
        translated_text: asStr(r.translated_text) ?? asStr(r.translated) ?? asStr(r.text) ?? '',
      };
    });
    return {
      page_index: pageIdx,
      filename: asStr(obj.filename) ?? asStr(obj.name),
      rel_path: asStr(obj.rel_path) ?? asStr(obj.path),
      regions,
    };
  });
  return { format: 'json', pages };
}

function parseLabelPlusExchange(raw: string): TextExchangeParseResult {
  const lines = raw.replace(/^\uFEFF/, '').split(/\r?\n/);
  const pages: ParsedTextPage[] = [];
  let curPage: ParsedTextPage | null = null;
  let curRegion: ParsedTextRegion | null = null;
  let textBuf: string[] = [];

  const flushRegion = () => {
    if (!curPage || !curRegion) return;
    while (textBuf.length > 0 && textBuf[textBuf.length - 1] === '') textBuf.pop();
    curRegion.translated_text = textBuf.join('\n');
    curPage.regions.push(curRegion);
    curRegion = null;
    textBuf = [];
  };

  for (const line of lines) {
    const pageMatch = /^>>>>>>>>\[(.*?)\]<<<<<<<<\s*$/.exec(line);
    if (pageMatch) {
      flushRegion();
      curPage = { filename: pageMatch[1].trim(), regions: [] };
      pages.push(curPage);
      continue;
    }
    const regMatch = /^----------------\[(\d+)\]----------------\[(.*?)\]\s*$/.exec(line);
    if (regMatch && curPage) {
      flushRegion();
      const coords = regMatch[2].split(',').map((s) => Number(s.trim()));
      const center: [number, number] | undefined =
        coords.length >= 2 && Number.isFinite(coords[0]) && Number.isFinite(coords[1])
          ? [coords[0], coords[1]]
          : undefined;
      curRegion = { index: Number(regMatch[1]), center, translated_text: '' };
      continue;
    }
    if (!curPage) continue;
    if (!curRegion) {
      const pMeta = /^#\s*page:\s*(\d+)\s*\|\s*path:\s*(.+)$/.exec(line);
      if (pMeta) {
        curPage.page_index = Number(pMeta[1]) - 1;
        curPage.rel_path = pMeta[2].trim();
      }
      continue;
    }
    const idMeta = /^#\s*id:\s*([^|]+)\|\s*bbox:\s*([0-9.,eE+-]+)\s*$/.exec(line);
    if (idMeta) {
      curRegion.region_id = idMeta[1].trim();
      curRegion.bbox = parseBboxTuple(idMeta[2].split(',').map(Number));
      continue;
    }
    const srcMeta = /^#\s*src:\s*(.*)$/.exec(line);
    if (srcMeta) {
      curRegion.source_text = srcMeta[1].replaceAll(' ⏎ ', '\n');
      continue;
    }
    textBuf.push(line);
  }
  flushRegion();

  if (pages.length === 0) throw new Error('未能识别有效的 LabelPlus 页面分隔头 >>>>>>>>[文件名]<<<<<<<<');
  return { format: 'labelplus', pages };
}

export function parseTextExchange(content: string, filenameHint = ''): TextExchangeParseResult {
  const trimmed = content.replace(/^\uFEFF/, '').trim();
  if (!trimmed) throw new Error('导入文本文件为空');
  if (trimmed.startsWith('{') || trimmed.startsWith('[') || filenameHint.toLowerCase().endsWith('.json')) {
    return parseJsonExchange(trimmed);
  }
  return parseLabelPlusExchange(trimmed);
}
