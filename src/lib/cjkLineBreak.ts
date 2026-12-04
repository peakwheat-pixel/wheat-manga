import type { RegionItem } from './types';

/** 避头标点（不得落于行首/列首） */
export const LINE_START_FORBIDDEN = new Set(
  '，。、．？！：；…—～·）〕】》」』”’〉!?,.;:)]}'.split(''),
);

/** 避尾标点（不得落于行尾/列尾） */
export const LINE_END_FORBIDDEN = new Set('（〔【《「『“‘〈([{<'.split(''));

function tokenizeLine(line: string): string[] {
  const chars = Array.from(line);
  const tokens: string[] = [];
  for (let i = 0; i < chars.length; ) {
    const ch = chars[i];
    if ((ch === '…' || ch === '—') && chars[i + 1] === ch) {
      tokens.push(ch + ch);
      i += 2;
      continue;
    }
    tokens.push(ch);
    i += 1;
  }
  return tokens;
}

function tokenWidth(tok: string): number {
  if (tok.length >= 2 && (tok[0] === '…' || tok[0] === '—')) return 2;
  const cp = tok.codePointAt(0) ?? 0;
  return cp <= 0x7f ? 0.55 : 1.0;
}

export function estimateMaxCharsPerLine(
  region: Pick<RegionItem, 'bbox_w' | 'bbox_h' | 'writing_mode' | 'font_size'>,
  pageW: number,
  pageH: number,
): number {
  const boxPxW = Math.max(24, region.bbox_w * pageW);
  const boxPxH = Math.max(24, region.bbox_h * pageH);
  const fs = region.font_size ?? Math.max(14, Math.min(pageW, pageH) * 0.022);
  const span = region.writing_mode === 'vertical' ? boxPxH : boxPxW;
  return Math.max(2, Math.floor((span * 0.88) / Math.max(10, fs)));
}

function wrapSingleLine(rawLine: string, limit: number): string[] {
  const tokens = tokenizeLine(rawLine.trim());
  if (tokens.length === 0) return [];
  const lines: string[][] = [[]];
  let curWidth = 0;

  for (let idx = 0; idx < tokens.length; idx += 1) {
    const tok = tokens[idx];
    const w = tokenWidth(tok);
    const curLine = lines[lines.length - 1];

    if (curLine.length > 0 && curWidth + w > limit) {
      if (LINE_START_FORBIDDEN.has(tok[0])) {
        // 连续避头标点（如 "？！" / "。》"）一并保留在当前行尾后再开启新行
        curLine.push(tok);
        while (idx + 1 < tokens.length && LINE_START_FORBIDDEN.has(tokens[idx + 1][0])) {
          idx += 1;
          curLine.push(tokens[idx]);
        }
        if (idx + 1 < tokens.length) {
          lines.push([]);
          curWidth = 0;
        }
        continue;
      }
      const pulled: string[] = [];
      while (curLine.length > 0 && LINE_END_FORBIDDEN.has(curLine[curLine.length - 1][0])) {
        pulled.unshift(curLine.pop()!);
      }
      if (pulled.length > 0) {
        lines.push([...pulled, tok]);
        curWidth = pulled.reduce((acc, t) => acc + tokenWidth(t), 0) + w;
        continue;
      }
      lines.push([tok]);
      curWidth = w;
      continue;
    }

    curLine.push(tok);
    curWidth += w;
  }

  return lines.map((l) => l.join('')).filter(Boolean);
}

/** 中文避头尾标点智能断行（尊重既有手动换行；连续避头标点如 "？！" 不拆分落行首） */
export function smartBreakCjkText(text: string, maxCharsPerLine: number): string {
  const normalized = text.replace(/\r\n?/g, '\n').trim();
  if (!normalized) return text;
  const limit = Math.max(2, maxCharsPerLine);

  const rawLines = normalized.split('\n');
  const outLines: string[] = [];
  for (const raw of rawLines) {
    if (!raw.trim()) {
      if (outLines.length > 0 && outLines[outLines.length - 1] !== '') {
        outLines.push('');
      }
      continue;
    }
    outLines.push(...wrapSingleLine(raw, limit));
  }
  return outLines.join('\n').trim();
}

/** 清除手动断行，保留双换行段落结构 */
export function stripManualLineBreaks(text: string): string {
  return text
    .replace(/\r\n?/g, '\n')
    .split(/\n{2,}/)
    .map((p) =>
      p
        .split('\n')
        .map((l) => l.trim())
        .filter(Boolean)
        .join(''),
    )
    .filter(Boolean)
    .join('\n\n');
}
