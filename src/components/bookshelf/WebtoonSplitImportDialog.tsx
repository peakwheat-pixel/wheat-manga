import { useEffect, useId, useRef, useState } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { FolderOpen, Images, Scissors } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { Input, Select } from '@/components/ui/Input';
import { api } from '@/lib/tauri';
import type { WebtoonSplitImportResult, WebtoonSplitOptions } from '@/lib/tauri_bookshelf';
import type { LanguageHint, SfxPolicy } from '@/lib/types';

type HeightPresetKey = 'compact' | 'standard' | 'loose';

const HEIGHT_PRESETS: Record<HeightPresetKey, { label: string; opts: Pick<WebtoonSplitOptions, 'target_height' | 'min_height' | 'max_height' | 'hard_max_height'> }> = {
  compact: { label: '紧凑 3,600 px（1800~7200）', opts: { target_height: 3600, min_height: 1800, max_height: 7200, hard_max_height: 16000 } },
  standard: { label: '标准 5,000 px（推荐，2400~10000）', opts: { target_height: 5000, min_height: 2400, max_height: 10000, hard_max_height: 20000 } },
  loose: { label: '宽松 8,000 px（3600~14000）', opts: { target_height: 8000, min_height: 3600, max_height: 14000, hard_max_height: 22000 } },
};

const isDriveRoot = (p: string) => /^[A-Za-z]:$/.test(p);

/** 基于源文件夹或散图父目录生成独立的切图输出目录名（绝不指向原目录） */
export function suggestWebtoonSplitOutputDir(sourceType: 'folder' | 'images', paths: string[]): string {
  const raw = paths[0]?.trim() ?? '';
  if (!raw) return '';
  const stripped = raw.replace(/[\\/]+$/, '');
  if (!stripped) return sourceType === 'folder' ? '/webtoon_smart_split' : '';
  if (sourceType === 'folder') {
    return isDriveRoot(stripped) ? `${stripped}\\webtoon_smart_split` : `${stripped}_smart_split`;
  }
  const sep = Math.max(stripped.lastIndexOf('/'), stripped.lastIndexOf('\\'));
  if (sep < 0) return `${stripped}_smart_split`;
  if (sep === 0) return '/webtoon_smart_split';
  const parent = stripped.slice(0, sep).replace(/[\\/]+$/, '');
  if (!parent) return '/webtoon_smart_split';
  return isDriveRoot(parent) ? `${parent}\\webtoon_smart_split` : `${parent}_smart_split`;
}

interface WebtoonSplitImportDialogProps {
  open: boolean;
  defaultLanguageHint: LanguageHint;
  defaultSfxPolicy: SfxPolicy;
  onClose: () => void;
  onImported: (res: WebtoonSplitImportResult) => Promise<void>;
}

export function WebtoonSplitImportDialog({
  open: isOpen,
  defaultLanguageHint,
  defaultSfxPolicy,
  onClose,
  onImported,
}: WebtoonSplitImportDialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [sourceType, setSourceType] = useState<'folder' | 'images'>('folder');
  const [paths, setPaths] = useState<string[]>([]);
  const [outputDir, setOutputDir] = useState('');
  const [mergeFirst, setMergeFirst] = useState(true);
  const [preset, setPreset] = useState<HeightPresetKey>('standard');
  const [outputFormat, setOutputFormat] = useState<'auto' | 'png'>('auto');
  const [languageHint, setLanguageHint] = useState<LanguageHint>(defaultLanguageHint);
  const [sfxPolicy, setSfxPolicy] = useState<SfxPolicy>(defaultSfxPolicy);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    const el = dialog.current;
    if (!el) return;
    if (isOpen) {
      setLanguageHint(defaultLanguageHint);
      setSfxPolicy(defaultSfxPolicy);
      setError('');
      if (!el.open) el.showModal();
    } else if (el.open) {
      el.close();
    }
  }, [isOpen, defaultLanguageHint, defaultSfxPolicy]);

  if (!isOpen) return null;

  const pickSourceFolder = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择条漫文件夹（只读原图）' });
    if (typeof selected === 'string' && selected.trim()) {
      setSourceType('folder');
      setPaths([selected]);
      setOutputDir(suggestWebtoonSplitOutputDir('folder', [selected]));
      setError('');
    }
  };

  const pickSourceImages = async () => {
    const selected = await open({
      multiple: true,
      title: '选择多张条漫图片（只读原图）',
      filters: [{ name: '图片文件', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'avif', 'jxl'] }],
    });
    if (Array.isArray(selected) && selected.length > 0) {
      setSourceType('images');
      setPaths(selected);
      setOutputDir(suggestWebtoonSplitOutputDir('images', selected));
      setError('');
    }
  };

  const pickOutputDir = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择切图另存目录（需为空目录）' });
    if (typeof selected === 'string' && selected.trim()) {
      setOutputDir(selected);
      setError('');
    }
  };

  const handleSubmit = async () => {
    if (!paths.length || !outputDir.trim() || running) return;
    setRunning(true);
    setError('');
    try {
      const res = await api.smartSplitImportWebtoon({
        source_type: sourceType,
        paths,
        output_dir: outputDir.trim(),
        language_hint: languageHint,
        sfx_policy: sfxPolicy,
        options: {
          merge_first: mergeFirst,
          ...HEIGHT_PRESETS[preset].opts,
          output_format: outputFormat,
        },
      });
      await onImported(res);
      setPaths([]);
      setOutputDir('');
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setRunning(false);
    }
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      onCancel={(e) => {
        e.preventDefault();
        if (!running) onClose();
      }}
      className="m-auto w-[calc(100%-2rem)] max-w-xl rounded-xl border border-[var(--border)] bg-[var(--surface)] p-0 text-[var(--ink)] shadow-xl backdrop:bg-slate-950/45"
    >
      <div className="flex items-center gap-2 border-b border-[var(--border)] px-5 py-4">
        <Scissors className="h-4 w-4 text-[var(--accent)]" />
        <h2 id={titleId} className="text-base font-semibold">条漫留白智能切图并导入</h2>
      </div>
      <div className="space-y-4 px-5 py-4 text-sm">
        <div className="space-y-1.5">
          <div className="text-xs font-medium text-[var(--ink-secondary)]">1. 选择条漫原件（只读）</div>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" disabled={running} onClick={() => void pickSourceFolder()}>
              <FolderOpen className="h-3.5 w-3.5" /> 选择条漫文件夹（保留分章）
            </Button>
            <Button size="sm" variant="outline" disabled={running} onClick={() => void pickSourceImages()}>
              <Images className="h-3.5 w-3.5" /> 选择多张条漫图片
            </Button>
          </div>
          {paths.length > 0 && (
            <p className="truncate rounded-md bg-[var(--surface-muted)] px-2.5 py-1.5 text-xs text-[var(--ink-secondary)]">
              {sourceType === 'folder' ? `文件夹：${paths[0]}` : `已选 ${paths.length} 张图片（首张：${paths[0]}）`}
            </p>
          )}
        </div>

        <div className="space-y-1.5">
          <label htmlFor="webtoon-split-outdir" className="block text-xs font-medium text-[var(--ink-secondary)]">
            2. 切图另存目录（将新建或使用空目录）
          </label>
          <div className="flex gap-2">
            <Input
              id="webtoon-split-outdir"
              value={outputDir}
              disabled={running}
              onChange={(e) => setOutputDir(e.target.value)}
              placeholder="选择来源后自动生成独立目录..."
            />
            <Button size="md" variant="outline" disabled={running} onClick={() => void pickOutputDir()}>
              更改目录
            </Button>
          </div>
          <p className="text-xs text-[var(--ink-muted)]">
            只读原图，切图另存到新目录后自动导入书架，绝不改动原文件；切块后建议在工作台使用「方案1B · Heretic（韩/英漫推荐）」＋「图文翻译＋校对」（韩漫配韩漫模板，英漫配英文条漫模板）。
          </p>
        </div>

        <div className="space-y-2.5 rounded-lg border border-[var(--border)] bg-[var(--surface-muted)]/60 p-3">
          <label className="flex items-start gap-2 text-xs cursor-pointer">
            <input
              type="checkbox"
              className="mt-0.5 accent-[var(--accent)]"
              checked={mergeFirst}
              disabled={running}
              onChange={(e) => setMergeFirst(e.target.checked)}
            />
            <span>
              <strong className="font-medium text-[var(--ink)]">先拼接同宽碎图再按留白重切</strong>
              <span className="block text-[var(--ink-muted)]">可修复网站固定高度硬切导致的断气泡；整话超长单图同样适用</span>
            </span>
          </label>

          <div className="grid grid-cols-2 gap-2">
            <div>
              <label htmlFor="split-preset" className="mb-1 block text-xs text-[var(--ink-secondary)]">目标高度档位</label>
              <Select id="split-preset" className="w-full text-xs" value={preset} disabled={running} onChange={(e) => setPreset(e.target.value as HeightPresetKey)}>
                {(Object.keys(HEIGHT_PRESETS) as HeightPresetKey[]).map((k) => (
                  <option key={k} value={k}>{HEIGHT_PRESETS[k].label}</option>
                ))}
              </Select>
            </div>
            <div>
              <label htmlFor="split-format" className="mb-1 block text-xs text-[var(--ink-secondary)]">输出图片格式</label>
              <Select id="split-format" className="w-full text-xs" value={outputFormat} disabled={running} onChange={(e) => setOutputFormat(e.target.value as 'auto' | 'png')}>
                <option value="auto">跟随原图（JPEG q=95 / PNG 无损）</option>
                <option value="png">统一无损 PNG</option>
              </Select>
            </div>
            <div>
              <label htmlFor="split-lang" className="mb-1 block text-xs text-[var(--ink-secondary)]">语言预设</label>
              <Select id="split-lang" className="w-full text-xs" value={languageHint} disabled={running} onChange={(e) => setLanguageHint(e.target.value as LanguageHint)}>
                <option value="auto">语言：自动</option>
                <option value="ja">日语</option>
                <option value="ko">韩语（条漫推荐）</option>
                <option value="en">英语（条漫推荐）</option>
              </Select>
            </div>
            <div>
              <label htmlFor="split-sfx" className="mb-1 block text-xs text-[var(--ink-secondary)]">拟声词策略</label>
              <Select id="split-sfx" className="w-full text-xs" value={sfxPolicy} disabled={running} onChange={(e) => setSfxPolicy(e.target.value as SfxPolicy)}>
                <option value="skip">跳过拟声词</option>
                <option value="translate">翻译拟声词</option>
              </Select>
            </div>
          </div>
        </div>

        {running && <p role="status" className="text-xs font-medium text-[var(--accent)]">正在智能检测留白并另存切图，请勿关闭窗口…</p>}
        {error && <p role="alert" className="text-xs text-[var(--danger)]">{error}</p>}
      </div>

      <div className="flex justify-end gap-2 border-t border-[var(--border)] px-5 py-3">
        <Button variant="ghost" disabled={running} onClick={onClose}>取消</Button>
        <Button variant="primary" disabled={running || paths.length === 0 || !outputDir.trim()} onClick={() => void handleSubmit()}>
          {running ? '切图导入中…' : '开始智能切图并导入'}
        </Button>
      </div>
    </dialog>
  );
}
