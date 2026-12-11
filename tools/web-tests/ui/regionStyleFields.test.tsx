// 单框样式输入框的取值范围（D12，NM-065）：min / max 提示与字号步进按钮都用后端钳制的值域，不再各写一套。
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, expect, it } from 'vitest';

import { RegionStyleFields, type StyleDraft } from '@/components/workbench/RegionStyleFields';

const base: StyleDraft = { fs: '24', lh: '1.25', ls: '0', rot: '0', tc: '#000000', sc: '#ffffff', sw: '1.5', bg: null };

function Harness(props: Partial<StyleDraft>) {
  const [draft, setDraft] = useState<StyleDraft>({ ...base, ...props });
  return <RegionStyleFields draftStyle={draft} disabled={false} onChange={(updater) => setDraft((s) => updater(s))} onCommit={() => {}} />;
}

const fontSizeInput = () => screen.getByPlaceholderText('自动') as HTMLInputElement;

afterEach(cleanup);

it('五个数值输入框的 min / max 就是后端钳制的值域', () => {
  render(<Harness />);
  // 按栏目标题文字找到所在 label 里的输入框：旋转那一栏的 label 里还含「置 0」按钮，不能按 label 直接取
  const inputUnder = (caption: string) => screen.getByText(caption).closest('label')?.querySelector('input') as HTMLInputElement;
  const boxes: [string, HTMLInputElement, string, string][] = [
    // 字号输入框没有和标题放进同一个 label（旁边还有「自动」按钮），按占位文字找
    ['字号(px)', fontSizeInput(), '6', '240'],
    ['行高', inputUnder('行高'), '0.8', '3'],
    ['字距(em)', inputUnder('字距(em)'), '-0.2', '1'],
    ['旋转(deg)', inputUnder('旋转(deg)'), '-180', '180'],
    ['描边宽', inputUnder('描边宽'), '0', '12'],
  ];
  for (const [label, box, min, max] of boxes) {
    expect(box.tagName, label).toBe('INPUT');
    expect([box.min, box.max], label).toEqual([min, max]);
  }
});

it('字号步进按钮停在同一个值域上，不再被旧上限 180 卡住', () => {
  render(<Harness fs="239" />);
  fireEvent.click(screen.getByTitle('字号 +2px'));
  expect(fontSizeInput().value).toBe('240');
  fireEvent.click(screen.getByTitle('字号 +2px'));
  expect(fontSizeInput().value, '到上限后不能再加').toBe('240');

  fireEvent.change(fontSizeInput(), { target: { value: '7' } });
  fireEvent.click(screen.getByTitle('字号 -2px'));
  expect(fontSizeInput().value).toBe('6');
  fireEvent.click(screen.getByTitle('字号 -2px'));
  expect(fontSizeInput().value, '到下限后不能再减').toBe('6');
});
