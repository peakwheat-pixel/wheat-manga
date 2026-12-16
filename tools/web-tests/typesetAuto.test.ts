import assert from 'node:assert/strict';
import { test } from 'node:test';

import { computeAutoFontSize } from '../../src/lib/autoFontFit.ts';
import { customFontCssFamily } from '../../src/lib/fontFamily.ts';
import { captureGlyphs } from '../../src/lib/pdfGlyphLayout.ts';
import { wrapHorizontalParagraphs, wrapVerticalCells } from '../../src/lib/textWrap.ts';
import {
  DEFAULT_TYPESET_POLICY, firstEditStyle,
  parseTypesetPolicy,
  effectiveFontSize,
  resolveEffectiveStroke,
  resolveEffectiveBlockAlign,
  resolveEffectiveBoxPx,
  resolveEffectiveFontFamily,
  resolveEffectiveRegionDraftDefaults,
  resolveEffectiveTextColor,
  resolveEffectiveWritingMode,
  shouldAutoFitFontSize,
} from '../../src/lib/typesetPolicy.ts';
import type { FontItem, RegionItem } from '../../src/lib/types.ts';

function fakeCtx(charWidth = 10): CanvasRenderingContext2D {
  const measureText = (s: string) => {
    const fsMatch = /([0-9.]+)px/.exec(ctx.font || '');
    const fs = fsMatch ? Number(fsMatch[1]) : charWidth;
    return { width: Array.from(s).length * fs };
  };
  const ctx = { font: '16px sans-serif', measureText } as unknown as CanvasRenderingContext2D;
  return ctx;
}

function makeRegion(patch: Partial<RegionItem> = {}): RegionItem {
  return {
    id: 'r1',
    page_id: 'p1',
    sort_order: 0,
    panel_index: null,
    bbox_x: 0.1,
    bbox_y: 0.1,
    bbox_w: 0.18,
    bbox_h: 0.25,
    polygon_json: null,
    in_bubble: true,
    is_sfx: false,
    source_text: '元テキスト',
    translated_text: '这是一段中文对白',
    font_family: null,
    font_size: null,
    writing_mode: 'vertical',
    text_color: '#000000',
    stroke_color: '#ffffff',
    bg_color: null,
    stroke_width: 0,
    rotation: 0,
    line_height: 1.15,
    letter_spacing: 0,
    text_align: 'center',
    style_json: '{}',
    inpaint_mode: 'lama',
    translation_locked: false,
    inpaint_locked: false,
    region_locked: false,
    manual_edited: false,
    updated_at: '',
    ...patch,
  };
}

const SAMPLE_FONTS: FontItem[] = [
  { name: 'NotoSerifCJK-Regular', filename: 'NotoSerifCJK-Regular.otf', path: 'fonts/NotoSerifCJK-Regular.otf', format: 'otf', source: 'custom' },
  { name: '思源黑体SourceHanSansK-Bold', filename: 'SourceHanSansK-Bold.TTF', path: 'fonts/SourceHanSansK-Bold.TTF', format: 'ttf', source: 'custom' },
  { name: '华康抖抖体W5', filename: 'DouDou.TTF', path: 'fonts/DouDou.TTF', format: 'ttf', source: 'custom' },
  { name: 'Microsoft YaHei', filename: 'msyh.ttc', path: 'C:/Windows/Fonts/msyh.ttc', format: 'ttc', source: 'system' },
];

test('parseTypesetPolicy 默认值与数值钳制正确', () => {
  const def = parseTypesetPolicy(null);
  assert.equal(def.autoFontEnabled, true);
  assert.equal(def.autoFontSize, true);
  assert.equal(def.defaultLineHeight, 1.15);
  assert.equal(def.defaultStrokeWidth, 3);

  const clamped = parseTypesetPolicy({
    'typeset.font_size_offset': 99,
    'typeset.default_line_height': 0.2,
    'typeset.auto_font_enabled': false,
  });
  assert.equal(clamped.fontSizeOffset, 20);
  assert.equal(clamped.defaultLineHeight, 0.8);
  assert.equal(clamped.autoFontEnabled, false);
});

test('自动字体优先外置 fonts/ 并按对白/旁白/拟声词分流，绝不覆盖显式指定字体', () => {
  const dlgStack = resolveEffectiveFontFamily(makeRegion({ in_bubble: true, is_sfx: false }), SAMPLE_FONTS, DEFAULT_TYPESET_POLICY);
  assert.ok(dlgStack.includes(customFontCssFamily(SAMPLE_FONTS[1])));

  const narStack = resolveEffectiveFontFamily(makeRegion({ in_bubble: false, is_sfx: false }), SAMPLE_FONTS, DEFAULT_TYPESET_POLICY);
  assert.ok(narStack.includes(customFontCssFamily(SAMPLE_FONTS[0])));

  const sfxStack = resolveEffectiveFontFamily(makeRegion({ in_bubble: false, is_sfx: true }), SAMPLE_FONTS, DEFAULT_TYPESET_POLICY);
  assert.ok(sfxStack.includes(customFontCssFamily(SAMPLE_FONTS[2])));

  const explicit = resolveEffectiveFontFamily(makeRegion({ font_family: 'KaiTi' }), SAMPLE_FONTS, DEFAULT_TYPESET_POLICY);
  assert.ok(explicit.startsWith('"KaiTi"'));
});

test('shouldAutoFitFontSize 严格保护手工精修与三把锁', () => {
  assert.equal(shouldAutoFitFontSize(makeRegion({ font_size: 24, manual_edited: false }), DEFAULT_TYPESET_POLICY), true);
  assert.equal(shouldAutoFitFontSize(makeRegion({ font_size: 24, manual_edited: true }), DEFAULT_TYPESET_POLICY), false);
  assert.equal(shouldAutoFitFontSize(makeRegion({ font_size: 24, region_locked: true }), DEFAULT_TYPESET_POLICY), false);
  assert.equal(shouldAutoFitFontSize(makeRegion({ font_size: 24, translation_locked: true }), DEFAULT_TYPESET_POLICY), false);
  assert.equal(shouldAutoFitFontSize(makeRegion({ font_size: null, manual_edited: true }), DEFAULT_TYPESET_POLICY), true);
});

test('computeAutoFontSize 根据气泡面积与正负全局偏移正确缩放', () => {
  const ctx = fakeCtx();
  const shortBubble = makeRegion({ translated_text: '好！', bbox_w: 0.16, bbox_h: 0.2 });
  const longBubble = makeRegion({ translated_text: '这是一句非常长非常长需要折行很多次的解释性对白台词', bbox_w: 0.16, bbox_h: 0.2 });
  const rShort = computeAutoFontSize(ctx, shortBubble, 1200, 1700, 'sans-serif', DEFAULT_TYPESET_POLICY);
  const rLong = computeAutoFontSize(ctx, longBubble, 1200, 1700, 'sans-serif', DEFAULT_TYPESET_POLICY);
  assert.ok(rShort.fontSize > rLong.fontSize, '短文本在同气泡内应获得更大字号');

  const boosted = computeAutoFontSize(ctx, longBubble, 1200, 1700, 'sans-serif', { ...DEFAULT_TYPESET_POLICY, fontSizeOffset: 4 });
  assert.equal(boosted.fontSize, rLong.baseAutoSize + 4);
});

test('竖排排版修复半角！？横躺、双符号纵中横与避头尾标点', () => {
  const cols = wrapVerticalCells('真的吗?真的!!……好吧，。', 300, 24);
  const flat = cols.flat();
  const qCell = flat.find((c) => c.text === '？');
  assert.ok(qCell && !qCell.rotate, '半角 ? 应转正立全角 ？ 不旋转');
  const tcyCell = flat.find((c) => c.text === '！！' && c.tcy);
  assert.ok(tcyCell && !tcyCell.rotate, '连续 !! 应合并为纵中横单元');
  const ellCell = flat.find((c) => c.text === '……');
  assert.ok(ellCell && ellCell.rotate, '省略号应作为整体不断开');

  // 严格列高测试避头标点不落列首
  const wrapped = wrapVerticalCells('你好，世界', 48, 24);
  assert.equal(wrapped[0].map((c) => c.text).join(''), '你好，');
  assert.equal(wrapped[1].map((c) => c.text).join(''), '世界');
});

test('横排全部为避尾标点时不丢字符', () => {
  const lines = wrapHorizontalParagraphs(fakeCtx(), '（（（', 20, 0);
  assert.equal(lines.map((l) => l.text).join(''), '（（（');
});

test('旧书未精修气泡进入精修面板时保持自动字号与默认白边，绝不发生跳变', () => {
  const legacyRegion = makeRegion({
    font_size: 20,
    stroke_width: 0,
    stroke_color: '#ffffff',
    line_height: 1.25,
    manual_edited: false,
  });
  const eff = resolveEffectiveRegionDraftDefaults(legacyRegion, DEFAULT_TYPESET_POLICY);
  assert.equal(eff.fontSize, null);
  assert.equal(eff.strokeWidth, 3);
  assert.equal(eff.strokeColor, '#ffffff');
  assert.equal(eff.lineHeight, 1.15);

  const manualRegion = makeRegion({
    font_size: 20,
    stroke_width: 0,
    line_height: 1.25,
    manual_edited: true,
  });
  const effManual = resolveEffectiveRegionDraftDefaults(manualRegion, DEFAULT_TYPESET_POLICY);
  assert.equal(effManual.fontSize, 20);
  assert.equal(effManual.strokeWidth, 0);
  assert.equal(effManual.lineHeight, 1.25);
});

test('竖排纵中横 tcy 在 PDF 文本层拆分为独立横排 run，且后序竖排字坐标不错位', () => {
  const ctx = fakeCtx();
  const fs = 24;
  const stepY = 24;
  const tcyFs = fs * 0.82;
  const layout = {
    cx: 500, cy: 500, angle: 0, width: 1000, height: 1000,
    clip: { left: -120, right: 120, top: -180, bottom: 180 },
    fs, stroke: 3, step: stepY, vertical: true,
  };
  const out = [];
  captureGlyphs(ctx, [
    { ch: '住', x: 0, y: -48, advance: stepY, sideways: false },
    { ch: '手', x: 0, y: -24, advance: stepY, sideways: false },
  ], layout, out);
  const halfOffset = tcyFs * 0.28;
  const tcyAdv = tcyFs * 0.56;
  captureGlyphs(ctx, [
    { ch: '！', x: -halfOffset - halfOffset, y: 0, advance: tcyAdv, sideways: false },
    { ch: '！', x: halfOffset - halfOffset, y: 0, advance: tcyAdv, sideways: false },
  ], { ...layout, fs: tcyFs, vertical: false, step: tcyFs }, out);
  captureGlyphs(ctx, [
    { ch: '快', x: 0, y: 24, advance: stepY, sideways: false },
    { ch: '逃', x: 0, y: 48, advance: stepY, sideways: false },
  ], layout, out);

  assert.equal(out.length, 3);
  assert.equal(out[0].text, '住手');
  assert.equal(out[0].vertical, true);
  assert.equal(out[1].text, '！！');
  assert.equal(out[1].vertical, false);
  assert.equal(out[2].text, '快逃');
  assert.equal(out[2].vertical, true);
  // 第 0 格 y=-48，第 3 格 y=+24，差值为 3 * stepY = 72，归一化后 0.072
  const deltaY = (out[2].y - out[0].y) * 1000;
  assert.ok(Math.abs(deltaY - 72) < 1e-4, `后序竖排字符 y 差值应为 72，实际为 ${deltaY}`);
});

test('全局气泡框扩缩、方向/块对齐/文字颜色策略解析正确且严格保护锁定气泡', () => {
  const pol = parseTypesetPolicy({
    'typeset.box_padding_px': 150,
    'typeset.default_font_size': 28,
    'typeset.default_writing_mode': 'horizontal',
    'typeset.default_block_align': 'end',
    'typeset.auto_text_color': false,
    'typeset.default_text_color': '#224466',
  });
  assert.equal(pol.boxPaddingPx, 80);
  assert.equal(pol.defaultFontSize, 28);
  assert.equal(pol.defaultWritingMode, 'horizontal');
  assert.equal(pol.defaultBlockAlign, 'end');
  assert.equal(pol.autoTextColor, false);
  assert.equal(pol.defaultTextColor, '#224466');

  const unlocked = makeRegion({ bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2, region_locked: false, manual_edited: false });
  const box = resolveEffectiveBoxPx(unlocked, 1000, 1000, { ...DEFAULT_TYPESET_POLICY, boxPaddingPx: 20 });
  assert.equal(box.bw, 240);
  assert.equal(box.bh, 240);
  assert.equal(box.bx, 80);

  const locked = makeRegion({ bbox_x: 0.1, bbox_y: 0.1, bbox_w: 0.2, bbox_h: 0.2, region_locked: true });
  const lockedBox = resolveEffectiveBoxPx(locked, 1000, 1000, { ...DEFAULT_TYPESET_POLICY, boxPaddingPx: 20 });
  assert.equal(lockedBox.bw, 200);

  assert.equal(resolveEffectiveWritingMode(unlocked, pol), 'horizontal');
  assert.equal(resolveEffectiveTextColor(unlocked, pol), '#224466');
  assert.equal(resolveEffectiveBlockAlign(unlocked, pol), 'end');
  assert.equal(resolveEffectiveBlockAlign(makeRegion({ manual_edited: true, style_json: '{"block_align":"start"}' }), pol), 'start');
});

test('固定字号覆盖自动分析结果，绘制与精修初始化一致，保留局部字号', () => {
  const policy = { ...DEFAULT_TYPESET_POLICY, autoFontSize: false, defaultFontSize: 42 };
  for (const font_size of [null, 21]) {
    const r = makeRegion({ font_size });
    assert.equal(effectiveFontSize(r, policy), 42);
    assert.equal(resolveEffectiveRegionDraftDefaults(r, policy).fontSize, 42);
    for (const flag of ['manual_edited', 'translation_locked', 'region_locked']) {
      assert.equal(effectiveFontSize({ ...r, [flag]: true }, policy), font_size);
    }
  }
});

test('默认描边按实际字色保护对比度，手工显式描边不受影响', () => {
  const r = makeRegion({ stroke_width: 3, stroke_color: '#a59592', text_color: '#2e1916', manual_edited: false });
  const p = { ...DEFAULT_TYPESET_POLICY, defaultStrokeColor: '#103050' };
  assert.equal(resolveEffectiveStroke(r, p, 1200, 1600).color, '#103050');
  assert.equal(resolveEffectiveRegionDraftDefaults(r, p).strokeColor, '#103050');
  assert.equal(resolveEffectiveStroke({ ...r, manual_edited: true, stroke_width: 2, stroke_color: '#ffffff' }, p, 1200, 1600).color, '#ffffff');
  const light = { ...p, autoTextColor: false, defaultTextColor: '#ffffff', defaultStrokeColor: '#ffffff' };
  assert.equal(resolveEffectiveStroke(r, light, 1200, 1600).color, '#000000');
});

test('首次只改译文时保留生效样式和已有元数据', () => {
  const region = makeRegion({ manual_edited: false, writing_mode: 'vertical', text_align: 'start',
    text_color: '#000000', style_json: '{"tag":"kept","block_align":"start"}' });
  const policy = { ...DEFAULT_TYPESET_POLICY, autoTextColor: false, defaultTextColor: '#314159',
    defaultWritingMode: 'horizontal' as const, defaultBlockAlign: 'end' as const };
  const patch = firstEditStyle(region, policy);
  assert.equal(patch.text_color, '#314159');
  assert.equal(patch.writing_mode, 'horizontal');
  assert.equal(patch.text_align, 'center');
  assert.deepEqual(JSON.parse(patch.style_json!), { tag: 'kept', block_align: 'end' });
  assert.deepEqual(firstEditStyle({ ...region, manual_edited: true }, policy), {});
});
