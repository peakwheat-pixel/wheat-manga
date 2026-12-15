import { useEffect, useState } from 'react';
import { Button } from '@/components/ui/Button';
import { Card } from '@/components/ui/Card';
import { Input, Select } from '@/components/ui/Input';
import { customFontCssFamily, systemFontCssFamily, ensureCustomFontLoaded } from '@/lib/fontLoader';
import { fontDisplayName } from '@/lib/fontFamily';
import type { FontItem } from '@/lib/types';
import { FontOptionsSelect } from './TypesetDefaultsCard';

const roles = [
  ['对白', 'typeset.default_font_family'],
  ['旁白 / 气泡外', 'typeset.narration_font_family'],
  ['拟声词', 'typeset.sfx_font_family'],
] as const;
const family = (f: FontItem) => f.source === 'custom' ? customFontCssFamily(f) : systemFontCssFamily(f);

export function FontsManageCard({ fontsDir, fonts, onOpenFontsDir, onRescanFonts, settings, save }: {
  fontsDir: string; fonts: FontItem[]; onOpenFontsDir: () => void; onRescanFonts: () => void;
  settings: Record<string, unknown>; save: (key: string, value: unknown) => Promise<void>;
}) {
  const [query, search] = useState('');
  const [source, filter] = useState('');
  const [file, pick] = useState('');
  const [sample, type] = useState('等等！我们明天再见吧。');
  const [loaded, setLoaded] = useState('');
  const custom = fonts.filter(f => f.source === 'custom');
  const results = fonts.filter(f => (!source || f.source === source) &&
    [fontDisplayName(f), f.filename, family(f)].join(' ').toLowerCase().includes(query.trim().toLowerCase()));
  const selected = results.find(f => f.path === file) ?? results[0];
  useEffect(() => {
    let live = true;
    setLoaded('');
    if (selected) void ensureCustomFontLoaded(selected).then(name => {
      if (live) setLoaded(name);
    }, () => { if (live) setLoaded('!'); });
    return () => { live = false; };
  }, [selected]);

  return <Card className="space-y-5 p-5 text-xs">
    <div>
      <h2 className="text-base font-semibold">漫画用字</h2>
      <p className="my-2 text-[var(--ink-muted)]">先选对白字体。旁白和拟声词可跟随对白，也可以分别指定。与「排版样式」同步，已单独指定字体的文字框保留原设置。</p>
      <div className="grid gap-3 md:grid-cols-3">
        {roles.map(([label, key], i) => <FontOptionsSelect key={key} fonts={fonts} label={label}
          value={String(settings[key] ?? '')} emptyLabel={i ? '跟随对白' : '自动选择'}
          onChange={value => void save(key, value)} />)}
      </div>
      <label className="mt-3 flex gap-2"><input type="checkbox" checked={settings['typeset.auto_font_enabled'] !== false}
        onChange={e => void save('typeset.auto_font_enabled', e.target.checked)} />自动选择时优先使用外置字体</label>
    </div>
    <div className="space-y-3 border-t border-[var(--border)] pt-4">
      <h3 className="text-sm font-semibold">试字与应用</h3>
      <div className="flex gap-2">
        <Input placeholder="搜索字体名称或文件名" value={query} onChange={e => search(e.target.value)} />
        <Select aria-label="字体来源" value={source} onChange={e => filter(e.target.value)}>
          <option value="">全部 ({fonts.length})</option><option value="custom">外置 ({custom.length})</option>
          <option value="system">系统 ({fonts.length - custom.length})</option>
        </Select>
      </div>
      {selected ? <div className="grid gap-4 md:grid-cols-[minmax(160px,1fr)_2fr]">
        <div className="max-h-52 overflow-y-auto rounded-lg border border-[var(--border)] p-1">
          {results.map(f => <button key={f.path} title={f.filename} aria-pressed={f === selected}
            className="block w-full truncate rounded p-2 text-left hover:bg-[var(--bg)] aria-pressed:bg-blue-600 aria-pressed:text-white"
            onClick={() => pick(f.path)}>{fontDisplayName(f)}</button>)}
        </div>
        <div className="min-w-0 space-y-3">
          <div>{selected.source === 'custom' ? '外置' : '系统'} · {selected.filename}</div>
          <Input aria-label="试字内容" value={sample} onChange={e => type(e.target.value)} />
          <div className="rounded-lg bg-[var(--bg)] p-4 text-xl" style={{ fontFamily: JSON.stringify(loaded) }}>
            {loaded === '!' ? '字体加载失败，请检查文件后重新扫描' : loaded ? sample : '正在加载…'}
          </div>
          <div className="flex flex-wrap gap-2">{roles.map(([label, key]) =>
            <Button key={key} size="sm" variant="outline" disabled={loaded !== family(selected) || settings[key] === loaded}
              onClick={() => void save(key, loaded)}>{settings[key] === loaded ? '已用于' : '用于'}{label}</Button>)}</div>
          <p className="text-[var(--ink-muted)]">字体缺少的字形可能由系统补齐。点击上方按钮才会应用试字字体。</p>
        </div>
      </div> : <p>没有匹配字体，请更换关键词或添加外置字体。</p>}
    </div>
    <div className="space-y-2 border-t border-[var(--border)] pt-3">
      <h3 className="text-sm font-semibold">添加外置字体</h3>
      <p>打开目录，放入有使用权的 .ttf 或 .otf 文件，重新扫描后在上方试字。</p>
      <p className="break-all text-[var(--ink-muted)]">{fontsDir}</p>
      <div className="flex gap-2"><Button size="sm" variant="outline" onClick={onOpenFontsDir}>打开字体目录</Button>
        <Button size="sm" variant="secondary" onClick={onRescanFonts}>重新扫描字体</Button></div>
    </div>
  </Card>;
}
