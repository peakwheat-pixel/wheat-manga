import type { RegionItem } from './types';

/** 避头标点（不得落于行首/列首） */
const LINE_START_FORBIDDEN = new Set(
  '，。、．？！：；…—～·）〕】》」』”’〉!?,.;:)]}'.split(''),
);

/** 避尾标点（不得落于行尾/列尾） */
const LINE_END_FORBIDDEN = new Set('（〔【《「『“‘〈([{<'.split(''));

function tokenizeParagraph(paragraph: string): string[] {
  const tokens: string[] = [];
  for (let i = 0; i < paragraph.length; ) {
    const ch = paragraph[i];
    if ((ch === '…' || ch === '—') && paragraph[i + 1] === ch) {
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
  if (tok.length >= 2) return 2;
  const code = tok.charCodeAt(0);
  return code <= 0x7f ? 0.55 : 1.0;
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

/** 中文避头尾标点智能断行 */
export function smartBreakCjkText(text: string, maxCharsPerLine: number): string {
  const normalized = text.replace(/\r\n?/g, '\n').trim();
  if (!normalized) return text;
  const limit = Math.max(2, maxCharsPerLine);

  const paragraphs = normalized.split(/\n{2,}/);
  const formatted = paragraphs.map((para) => {
    const compact = para
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean)
      .join('');
    const tokens = tokenizeParagraph(compact);
    if (tokens.length === 0) return '';

    const lines: string[][] = [[]];
    let curWidth = 0;

    for (let idx = 0; idx < tokens.length; idx += 1) {
      const tok = tokens[idx];
      const w = tokenWidth(tok);
      const curLine = lines[lines.length - 1];

      if (curLine.length > 0 && curWidth + w > limit) {
        if (LINE_START_FORBIDDEN.has(tok[0])) {
          // 避头标点优先挤入当前行尾再换行
          curLine.push(tok);
          if (idx + 1 < tokens.length) {
            lines.push([]);
            curWidth = 0;
          }
          continue;
        }
        const tail = curLine[curLine.length - 1];
        if (tail && LINE_END_FORBIDDEN.has(tail[0])) {
          // 避尾标点不得留于行尾，连同后续推入下一行
          curLine.pop();
          lines.push([tail, tok]);
          curWidth = tokenWidth(tail) + w;
          continue;
        }
        lines.push([tok]);
        curWidth = w;
        continue;
      }

      curLine.push(tok);
      curWidth += w;
    }

    return lines
      .map((l) => l.join(''))
      .filter(Boolean)
      .join('\n');
  });

  return formatted.filter(Boolean).join('\n\n');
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
