import assert from 'node:assert/strict';
import test from 'node:test';

import {
  DEFAULT_TYPESET_POLICY,
  resolveEffectiveRegionDraftDefaults,
  resolveEffectiveStroke,
  resolveEffectiveTextColor,
} from '../../src/lib/typesetPolicy.ts';
import type { RegionItem } from '../../src/lib/types.ts';

function makeRegion(overrides: Partial<RegionItem> = {}): RegionItem {
  return {
    id: 'r1',
    page_id: 'p1',
    sort_order: 0,
    panel_index: null,
    bbox_x: 0.1,
    bbox_y: 0.1,
    bbox_w: 0.3,
    bbox_h: 0.3,
    polygon_json: null,
    in_bubble: true,
    is_sfx: false,
    source_text: '으아',
    translated_text: '呃啊',
    font_family: null,
    font_size: null,
    writing_mode: 'horizontal',
    text_color: '#2e1916',
    stroke_color: '#a59592',
    bg_color: '#ffffff',
    stroke_width: 3,
    rotation: 0,
    line_height: 1.25,
    letter_spacing: 0,
    text_align: 'center',
    style_json: '{}',
    inpaint_mode: 'lama',
    translation_locked: false,
    inpaint_locked: false,
    region_locked: false,
    manual_edited: false,
    updated_at: '2026-12-16',
    ...overrides,
  };
}

test('方案 A+1：存量偏灰/暗褐字与白红脏描边自动归位为默认黑字白边', () => {
  const policy = { ...DEFAULT_TYPESET_POLICY };
  for (const tc of ['#2e1916', '#302826', '#424242', '#8d8d8d', '#d2d2d2']) {
    const r = makeRegion({ text_color: tc, stroke_color: '#a59592', bg_color: '#ffffff', stroke_width: 3 });
    assert.equal(resolveEffectiveTextColor(r, policy), '#000000', `${tc} 应归位为 #000000`);
    assert.equal(resolveEffectiveStroke(r, policy, 690, 2600).color, '#ffffff');
    assert.equal(resolveEffectiveRegionDraftDefaults(r, policy).strokeColor, '#ffffff');
  }
});

test('方案 A+1：真实彩字与暗底反白字保留原字色，浅字配白边时自动切黑描边', () => {
  const policy = { ...DEFAULT_TYPESET_POLICY };

  // 高饱和彩字保留真实色号，描边跟随全局白边
  const red = makeRegion({ text_color: '#ea6f5e', bg_color: '#ffffff' });
  assert.equal(resolveEffectiveTextColor(red, policy), '#ea6f5e');
  assert.equal(resolveEffectiveStroke(red, policy, 1200, 1600).color, '#ffffff');

  // 中暗底上的浅粉白字保留原色，同时自动切换黑描边防撞色
  const lightPink = makeRegion({ text_color: '#e0c6cf', bg_color: '#c2a078' });
  assert.equal(resolveEffectiveTextColor(lightPink, policy), '#e0c6cf');
  assert.equal(resolveEffectiveStroke(lightPink, policy, 1200, 1600).color, '#000000');

  // 黑底白字保留白字，自动切换黑描边
  const invWhite = makeRegion({ text_color: '#f0f0f0', bg_color: '#101010' });
  assert.equal(resolveEffectiveTextColor(invWhite, policy), '#f0f0f0');
  assert.equal(resolveEffectiveStroke(invWhite, policy, 1200, 1600).color, '#000000');
});

test('手工精修框完整保留自定义字色与描边，关闭默认描边对未精修框实时生效', () => {
  const edited = makeRegion({ manual_edited: true, text_color: '#424242', stroke_color: '#ff00aa', stroke_width: 4 });
  assert.equal(resolveEffectiveTextColor(edited, DEFAULT_TYPESET_POLICY), '#424242');
  assert.deepEqual(resolveEffectiveStroke(edited, DEFAULT_TYPESET_POLICY, 1200, 1600), { color: '#ff00aa', width: 4 });

  const noStrokePolicy = { ...DEFAULT_TYPESET_POLICY, defaultStrokeEnabled: false };
  const autoBox = makeRegion({ manual_edited: false, stroke_width: 3, stroke_color: '#a59592' });
  assert.deepEqual(resolveEffectiveStroke(autoBox, noStrokePolicy, 1200, 1600), { color: null, width: 0 });
});
