// 页码范围解析与 JSON / LabelPlus 校对文本导入导出单元测试
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { parsePageRange } from '../../src/lib/pageRange.ts';
import {
  exportBookToJson,
  exportBookToLabelPlus,
  parseTextExchange,
  planTextImport,
} from '../../src/lib/textExchange.ts';
import type { PageItem, RegionItem } from '../../src/lib/types.ts';

function makePage(id: string, page_index: number, rel_path: string, page_locked = false): PageItem {
  return {
    id,
    book_id: 'book-1',
    chapter_id: null,
    page_index,
    rel_path,
    width: 800,
    height: 1200,
    is_webtoon_strip: false,
    status: 'done',
    translate_status: 'done',
    inpaint_status: 'done',
    error_stage: null,
    error_message: null,
    page_locked,
    is_trashed: false,
    clean_image_path: null,
    updated_at: '2026-12-06T00:00:00Z',
  };
}

function makeRegion(
  id: string,
  page_id: string,
  sort_order: number,
  source_text: string,
  translated_text: string,
  translation_locked = false,
): RegionItem {
  return {
    id,
    page_id,
    sort_order,
    panel_index: null,
    bbox_x: 0.1 + sort_order * 0.1,
    bbox_y: 0.2,
    bbox_w: 0.15,
    bbox_h: 0.12,
    polygon_json: null,
    in_bubble: true,
    is_sfx: false,
    source_text,
    translated_text,
    font_family: null,
    font_size: null,
    writing_mode: 'vertical',
    text_color: '#111111',
    stroke_color: null,
    bg_color: null,
    stroke_width: 0,
    rotation: 0,
    line_height: 1.25,
    letter_spacing: 0,
    text_align: 'center',
    style_json: '{}',
    inpaint_mode: 'lama',
    translation_locked,
    inpaint_locked: false,
    region_locked: false,
    manual_edited: false,
    updated_at: '2026-12-06T00:00:00Z',
  };
}

test('parsePageRange 支持正常范围、去重及非法格式校验', () => {
  assert.deepEqual(parsePageRange('', 10), { indices: null, error: null });
  assert.deepEqual(parsePageRange('1-3，5, 2-4', 10), { indices: [0, 1, 2, 3, 4], error: null });
  assert.equal(parsePageRange('5-2', 10).indices, null);
  assert.ok(parsePageRange('5-2', 10).error);
  assert.ok(parsePageRange('1-12', 10).error);
  assert.ok(parsePageRange('abc', 10).error);
});

test('JSON 与 LabelPlus 导出导入往返并统计更新/锁跳过/未匹配', () => {
  const pages = [makePage('p1', 0, 'ch1/001.png'), makePage('p2', 1, 'ch1/002.png', true)];
  const r1 = makeRegion('r1', 'p1', 0, 'おはよう', '早安');
  const r2 = makeRegion('r2', 'p1', 1, 'ありがとう', '谢谢', true);
  const r3 = makeRegion('r3', 'p2', 0, 'さようなら', '再见');
  const map = new Map<string, RegionItem[]>([
    ['p1', [r1, r2]],
    ['p2', [r3]],
  ]);

  // 1. JSON 导出 + 修改并往返解析
  const jsonText = exportBookToJson('测试漫画', pages, map);
  const modifiedJson = jsonText
    .replace('"早安"', '"早上好！"')
    .replace('"谢谢"', '"非常感谢"')
    .replace('"再见"', '"回头见"');
  const parsedJson = parseTextExchange(modifiedJson, 'out.json');
  assert.equal(parsedJson.format, 'json');
  const planJson = planTextImport(pages, map, parsedJson.pages);
  assert.equal(planJson.willUpdateCount, 1);
  assert.equal(planJson.lockedSkippedCount, 2); // r2 译文锁 + p2 整页锁
  assert.equal(planJson.pageUpdates.get('p1')?.get('r1'), '早上好！');

  // 2. LabelPlus TXT 导出 + 多行译文与标准无注释块解析
  const lpText = exportBookToLabelPlus('测试漫画', pages, map);
  const modifiedLp = lpText.replace('早安', '早上好\n第二行');
  const parsedLp = parseTextExchange(modifiedLp, 'out.txt');
  assert.equal(parsedLp.format, 'labelplus');
  const planLp = planTextImport(pages, map, parsedLp.pages);
  assert.equal(planLp.willUpdateCount, 1);
  assert.equal(planLp.pageUpdates.get('p1')?.get('r1'), '早上好\n第二行');

  // 3. 标准第三方无注释 LabelPlus + 未匹配页面与气泡统计
  const rawLp = [
    '1,0',
    '-',
    '框内',
    '',
    '>>>>>>>>[001.png]<<<<<<<<',
    '----------------[1]----------------[0.175,0.26,1]',
    '新版早安',
    '----------------[9]----------------[0.95,0.95,1]',
    '孤儿气泡',
    '',
    '>>>>>>>>[999.png]<<<<<<<<',
    '----------------[1]----------------[0.5,0.5,1]',
    '不存在页气泡',
  ].join('\n');
  const parsedRaw = parseTextExchange(rawLp, 'third.txt');
  const planRaw = planTextImport(pages, map, parsedRaw.pages);
  assert.equal(planRaw.willUpdateCount, 1);
  assert.equal(planRaw.unmatchedCount, 2);
});
