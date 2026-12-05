import { LINE_END_FORBIDDEN, LINE_START_FORBIDDEN } from './cjkLineBreak.ts';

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

function measureTokenWidth(ctx: CanvasRenderingContext2D, tok: string, letterPx: number): number {
  const chars = Array.from(tok);
  let w = 0;
  for (let i = 0; i < chars.length; i += 1) {
    w += ctx.measureText(chars[i]).width + (i > 0 ? letterPx : 0);
  }
  return w;
}

function pushMeasuredLine(
  ctx: CanvasRenderingContext2D,
  out: { text: string; width: number }[],
  toks: string[],
  letterPx: number,
) {
  const text = toks.join('');
  out.push({ text, width: measureTokenWidth(ctx, text, letterPx) });
}

export function wrapHorizontalParagraphs(
  ctx: CanvasRenderingContext2D,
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
          curW = measureTokenWidth(ctx, pulled.join(''), letterPx);
          if (curW + measureTokenWidth(ctx, tok, letterPx) <= limit) {
            curToks.push(tok);
            curW = measureTokenWidth(ctx, curToks.join(''), letterPx);
            continue;
          }
        }
        curToks = pulled;
        curW = measureTokenWidth(ctx, pulled.join(''), letterPx);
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

export function wrapVerticalColumns(text: string, maxHeight: number, stepY: number): string[][] {
  const rawCols = text.replace(/\r\n?/g, '\n').split('\n');
  const maxChars = Math.max(1, Math.floor(maxHeight / Math.max(6, stepY)));
  const cols: string[][] = [];
  for (const raw of rawCols) {
    const chars = Array.from(raw);
    if (chars.length === 0) {
      cols.push([]);
      continue;
    }
    for (let i = 0; i < chars.length; i += maxChars) {
      cols.push(chars.slice(i, i + maxChars));
    }
  }
  return cols;
}
