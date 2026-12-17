import { LINE_END_FORBIDDEN, LINE_START_FORBIDDEN } from './cjkLineBreak.ts';

export type Canvas2DContext = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;

export interface VerticalCell {
  text: string;
  tcy: boolean;
  rotate: boolean;
  punctShift: boolean;
}

/** 竖排中需顺时针旋转 90° 的连接符、括号与引号（不含句末 ？/！ 与全角句逗号） */
const VERTICAL_ROTATE_CHARS = new Set(
  '—―－ー…⋯～~()（）[]〔〕【】《》「」『』〈〉-',
);
const VERTICAL_PUNCT_SHIFT = new Set(['，', '。', '、']);
const TCY_PUNCT_PAIRS = new Set(['!!', '??', '!?', '?!', '！！', '？？', '！？', '？！']);

function normalizeHalfVerticalPunct(ch: string): string {
  if (ch === '?') return '？';
  if (ch === '!') return '！';
  return ch;
}

function shouldRotateSingleVertical(ch: string): boolean {
  if (ch === '?' || ch === '!' || ch === '？' || ch === '！') return false;
  if (VERTICAL_ROTATE_CHARS.has(ch)) return true;
  const code = ch.codePointAt(0) ?? 0;
  return (code >= 0x30 && code <= 0x39) || (code >= 0x41 && code <= 0x5a) || (code >= 0x61 && code <= 0x7a);
}

export function tokenizeVerticalPara(para: string): VerticalCell[] {
  const chars = Array.from(para);
  const cells: VerticalCell[] = [];
  for (let i = 0; i < chars.length; ) {
    const ch = chars[i];
    const next = chars[i + 1];
    if ((ch === '…' || ch === '—') && next === ch) {
      cells.push({ text: ch + ch, tcy: false, rotate: true, punctShift: false });
      i += 2;
      continue;
    }
    if (next !== undefined && TCY_PUNCT_PAIRS.has(ch + next)) {
      const a = normalizeHalfVerticalPunct(ch);
      const b = normalizeHalfVerticalPunct(next);
      cells.push({ text: a + b, tcy: true, rotate: false, punctShift: false });
      i += 2;
      continue;
    }
    if (/^\d$/.test(ch) && next !== undefined && /^\d$/.test(next)) {
      const prev = i > 0 ? chars[i - 1] : '';
      const after = chars[i + 2] ?? '';
      if (!/^\d$/.test(prev) && !/^\d$/.test(after)) {
        cells.push({ text: ch + next, tcy: true, rotate: false, punctShift: false });
        i += 2;
        continue;
      }
    }
    const mapped = normalizeHalfVerticalPunct(ch);
    cells.push({
      text: mapped,
      tcy: false,
      rotate: shouldRotateSingleVertical(mapped),
      punctShift: VERTICAL_PUNCT_SHIFT.has(mapped),
    });
    i += 1;
  }
  return cells;
}

function cellHeightSteps(cell: VerticalCell): number {
  return !cell.tcy && cell.text.length >= 2 && (cell.text[0] === '…' || cell.text[0] === '—') ? 2 : 1;
}

function wrapSingleVerticalPara(cells: VerticalCell[], maxSteps: number): VerticalCell[][] {
  if (cells.length === 0) return [[]];
  const cols: VerticalCell[][] = [[]];
  let curSteps = 0;

  for (let idx = 0; idx < cells.length; idx += 1) {
    const cell = cells[idx];
    const h = cellHeightSteps(cell);
    const curCol = cols[cols.length - 1];
    if (curCol.length > 0 && curSteps + h > maxSteps) {
      const headCh = cell.text[0];
      if (LINE_START_FORBIDDEN.has(headCh)) {
        curCol.push(cell);
        while (idx + 1 < cells.length && LINE_START_FORBIDDEN.has(cells[idx + 1].text[0])) {
          idx += 1;
          curCol.push(cells[idx]);
        }
        if (idx + 1 < cells.length) {
          cols.push([]);
          curSteps = 0;
        }
        continue;
      }
      const pulled: VerticalCell[] = [];
      while (curCol.length > 0 && LINE_END_FORBIDDEN.has(curCol[curCol.length - 1].text[0])) {
        pulled.unshift(curCol.pop()!);
      }
      if (curCol.length > 0) {
        cols.push([...pulled, cell]);
        curSteps = pulled.reduce((acc, c) => acc + cellHeightSteps(c), 0) + h;
        continue;
      }
      curCol.push(...pulled);
    }
    curCol.push(cell);
    curSteps += h;
  }
  return cols.filter((c) => c.length > 0);
}

/** 竖排断列（支持纵中横、半角！？转全角正立、省略号/破折号不断开以及完整避头尾标点） */
export function wrapVerticalCells(text: string, maxHeight: number, stepY: number): VerticalCell[][] {
  const rawCols = text.replace(/\r\n?/g, '\n').split('\n');
  const maxSteps = Math.max(1, Math.floor(maxHeight / Math.max(6, stepY)));
  const cols: VerticalCell[][] = [];
  for (const raw of rawCols) {
    if (!raw.length) {
      cols.push([]);
      continue;
    }
    const cells = tokenizeVerticalPara(raw);
    cols.push(...wrapSingleVerticalPara(cells, maxSteps));
  }
  return cols;
}

export function wrapVerticalColumns(text: string, maxHeight: number, stepY: number): string[][] {
  return wrapVerticalCells(text, maxHeight, stepY).map((col) => col.map((c) => c.text));
}

function tokenizeHorizontalPara(para: string): string[] {
  const chars = Array.from(para);
  const tokens: string[] = [];
  let i = 0;
  while (i < chars.length) {
    const ch = chars[i];
    if ((ch === '…' || ch === '—') && chars[i + 1] === ch) {
      tokens.push(ch + ch);
      i += 2;
      continue;
    }
    if (/[A-Za-z0-9]/.test(ch)) {
      let word = ch;
      while (i + 1 < chars.length && /[A-Za-z0-9._'-]/.test(chars[i + 1])) {
        i += 1;
        word += chars[i];
      }
      tokens.push(word);
      i += 1;
      continue;
    }
    tokens.push(ch);
    i += 1;
  }
  return tokens;
}

function measureTokenWidth(ctx: Canvas2DContext, tok: string, letterPx: number): number {
  const chars = Array.from(tok);
  let w = 0;
  for (let i = 0; i < chars.length; i += 1) {
    w += ctx.measureText(chars[i]).width + (i > 0 ? letterPx : 0);
  }
  return w;
}

function pushMeasuredLine(
  ctx: Canvas2DContext,
  out: { text: string; width: number }[],
  toks: string[],
  letterPx: number,
) {
  const text = toks.join('');
  out.push({ text, width: measureTokenWidth(ctx, text, letterPx) });
}

export function wrapHorizontalParagraphs(
  ctx: Canvas2DContext,
  text: string,
  maxWidth: number,
  letterPx: number,
): { text: string; width: number }[] {
  const rawParagraphs = text.replace(/\r\n?/g, '\n').split('\n');
  const out: { text: string; width: number }[] = [];
  const limit = Math.max(12, maxWidth);

  for (const para of rawParagraphs) {
    const tokens = tokenizeHorizontalPara(para);
    if (tokens.length === 0) {
      out.push({ text: '', width: 0 });
      continue;
    }
    let curToks: string[] = [];
    let curW = 0;
    for (let idx = 0; idx < tokens.length; idx += 1) {
      const tok = tokens[idx];
      const tokW = measureTokenWidth(ctx, tok, letterPx) + (curToks.length > 0 ? letterPx : 0);
      if (curToks.length > 0 && curW + tokW > limit) {
        if (LINE_START_FORBIDDEN.has(tok[0])) {
          curToks.push(tok);
          while (idx + 1 < tokens.length && LINE_START_FORBIDDEN.has(tokens[idx + 1][0])) {
            idx += 1;
            curToks.push(tokens[idx]);
          }
          pushMeasuredLine(ctx, out, curToks, letterPx);
          curToks = [];
          curW = 0;
          continue;
        }
        const pulled: string[] = [];
        while (curToks.length > 0 && LINE_END_FORBIDDEN.has(curToks[curToks.length - 1][0])) {
          pulled.unshift(curToks.pop()!);
        }
        if (curToks.length > 0) {
          pushMeasuredLine(ctx, out, curToks, letterPx);
          curToks = pulled;
          curW = measureTokenWidth(ctx, curToks.join(''), letterPx);
          if (curW + measureTokenWidth(ctx, tok, letterPx) + (curToks.length > 0 ? letterPx : 0) <= limit) {
            curToks.push(tok);
            curW = measureTokenWidth(ctx, curToks.join(''), letterPx);
            continue;
          }
        } else {
          curToks = pulled;
          pushMeasuredLine(ctx, out, curToks, letterPx);
          curToks = [];
          curW = 0;
        }
      }
      if (curW + tokW > limit && Array.from(tok).length > 1) {
        for (const ch of Array.from(tok)) {
          const cw = ctx.measureText(ch).width + (curToks.length > 0 ? letterPx : 0);
          if (curToks.length > 0 && curW + cw > limit) {
            pushMeasuredLine(ctx, out, curToks, letterPx);
            curToks = [ch];
            curW = ctx.measureText(ch).width;
          } else {
            curToks.push(ch);
            curW += cw;
          }
        }
      } else {
        curToks.push(tok);
        curW = measureTokenWidth(ctx, curToks.join(''), letterPx);
      }
    }
    if (curToks.length > 0) {
      pushMeasuredLine(ctx, out, curToks, letterPx);
    }
  }
  return out;
}
