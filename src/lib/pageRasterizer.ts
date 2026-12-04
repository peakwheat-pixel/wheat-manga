import { customFontCssFamily, ensureCustomFontLoaded, resolveRegionFontFamily } from './fontLoader';
import { nmPageCleanUrl } from './tauri';
import type { ExportImageFormat, FontItem, PageItem, RegionItem } from './types';

const VERTICAL_ROTATE_CHARS = new Set('—…～()（）[]〔〕【】《》「」『』〈〉-');

function drawStyledGlyph(
  ctx: CanvasRenderingContext2D,
  ch: string,
  x: number,
  y: number,
  stroke: string | null,
  strokeWidth: number,
  verticalRotate: boolean,
) {
  ctx.save();
  ctx.translate(x, y);
  if (verticalRotate && VERTICAL_ROTATE_CHARS.has(ch)) {
    ctx.rotate(Math.PI / 2);
  }
  if (stroke && strokeWidth > 0) {
    ctx.lineJoin = 'round';
    ctx.lineWidth = strokeWidth * 2;
    ctx.strokeStyle = stroke;
    ctx.strokeText(ch, 0, 0);
  }
  ctx.fillText(ch, 0, 0);
  ctx.restore();
}

function drawRegionText(
  ctx: CanvasRenderingContext2D,
  r: RegionItem,
  pageW: number,
  pageH: number,
  fonts: FontItem[],
) {
  const txt = r.translated_text.trim();
  if (!txt) return;

  const fs = r.font_size ?? Math.max(14, Math.min(pageW, pageH) * 0.022);
  const fam = resolveRegionFontFamily(r.font_family, fonts);
  const bx = r.bbox_x * pageW;
  const by = r.bbox_y * pageH;
  const bw = Math.max(16, r.bbox_w * pageW);
  const bh = Math.max(16, r.bbox_h * pageH);
  const cx = bx + bw / 2;
  const cy = by + bh / 2;
  const lines = txt.replace(/\r\n?/g, '\n').split('\n');
  const lineStep = fs * (r.line_height || 1.25);

  ctx.save();
  ctx.translate(cx, cy);
  if (r.rotation) ctx.rotate((r.rotation * Math.PI) / 180);
  ctx.font = `${fs}px ${fam}`;
  ctx.fillStyle = r.text_color || '#000000';
  ctx.textBaseline = 'middle';

  const strokeCol = r.stroke_color && r.stroke_width > 0 ? r.stroke_color : null;
  const strokeW = r.stroke_width > 0 ? r.stroke_width : 0;

  if (r.writing_mode === 'vertical') {
    ctx.textAlign = 'center';
    const colCount = lines.length;
    const totalW = colCount * lineStep;
    const stepY = fs * (1 + Math.max(-0.15, r.letter_spacing || 0));
    lines.forEach((line, colIdx) => {
      const colX = totalW / 2 - (colIdx + 0.5) * lineStep;
      const chars = Array.from(line);
      const colH = chars.length * stepY;
      let startY = -colH / 2 + stepY / 2;
      if (r.text_align === 'start') startY = -bh / 2 + stepY / 2;
      else if (r.text_align === 'end') startY = bh / 2 - colH + stepY / 2;
      chars.forEach((ch, ci) => {
        drawStyledGlyph(ctx, ch, colX, startY + ci * stepY, strokeCol, strokeW, true);
      });
    });
  } else {
    ctx.textAlign = r.text_align === 'start' ? 'left' : r.text_align === 'end' ? 'right' : 'center';
    const anchorX = r.text_align === 'start' ? -bw / 2 : r.text_align === 'end' ? bw / 2 : 0;
    const totalH = lines.length * lineStep;
    const startY = -totalH / 2 + lineStep / 2;
    lines.forEach((line, rowIdx) => {
      const y = startY + rowIdx * lineStep;
      if (strokeCol && strokeW > 0) {
        ctx.lineJoin = 'round';
        ctx.lineWidth = strokeW * 2;
        ctx.strokeStyle = strokeCol;
        ctx.strokeText(line, anchorX, y, bw);
      }
      ctx.fillText(line, anchorX, y, bw);
    });
  }
  ctx.restore();
}

/** 复用工作台字体与排版参数将单页光栅化为目标格式二进制流，保证导出所见即所得 */
export async function rasterizePageToBytes(
  page: PageItem,
  regions: RegionItem[],
  fonts: FontItem[],
  imageFormat: ExportImageFormat,
  includeText: boolean,
): Promise<{ bytes: Uint8Array; width: number; height: number }> {
  const url = nmPageCleanUrl(page.id, page.updated_at);
  const resp = await fetch(url);
  if (!resp.ok) {
    throw new Error(`加载第 ${page.page_index + 1} 页底图失败 (${resp.status})`);
  }
  const blob = await resp.blob();
  const bitmap = await createImageBitmap(blob);

  try {
    if (includeText) {
      await Promise.all(
        regions.map(async (r) => {
          const target = r.font_family?.trim();
          if (!target) return;
          const custom = fonts.find(
            (f) => f.source === 'custom' && (customFontCssFamily(f) === target || f.filename === target || f.name === target),
          );
          if (custom) await ensureCustomFontLoaded(custom).catch(() => undefined);
        }),
      );
      if (typeof document !== 'undefined' && document.fonts) {
        await document.fonts.ready;
      }
    }

    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('浏览器 2D Canvas 上下文初始化失败');
    ctx.drawImage(bitmap, 0, 0);

    if (includeText) {
      for (const r of regions) {
        drawRegionText(ctx, r, bitmap.width, bitmap.height, fonts);
      }
    }

    const mime =
      imageFormat === 'jpeg'
        ? 'image/jpeg'
        : imageFormat === 'webp'
          ? 'image/webp'
          : 'image/png';
    const quality = imageFormat === 'jpeg' ? 0.92 : imageFormat === 'webp' ? 0.9 : undefined;

    const outBlob = await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error('导出画布编码图像失败'))),
        mime,
        quality,
      );
    });
    const bytes = new Uint8Array(await outBlob.arrayBuffer());
    return { bytes, width: bitmap.width, height: bitmap.height };
  } finally {
    bitmap.close();
  }
}
