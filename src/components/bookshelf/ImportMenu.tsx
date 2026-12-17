import { useState } from 'react';
import { ChevronDown, FileArchive, FileText, FolderOpen, Images, Scissors } from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import { Button } from '@/components/ui/Button';
import { Select } from '@/components/ui/Input';
import type { LanguageHint, SfxPolicy } from '@/lib/types';

interface ImportMenuProps {
  busy: boolean;
  languageHint: LanguageHint;
  sfxPolicy: SfxPolicy;
  onLanguageHintChange: (val: LanguageHint) => void;
  onSfxPolicyChange: (val: SfxPolicy) => void;
  onImportFolder: (path: string) => void;
  onImportArchive: (path: string) => void;
  onImportPdf: (path: string) => void;
  onImportImages: (paths: string[]) => void;
  onOpenWebtoonSplit: () => void;
}

export function ImportMenu({
  busy,
  languageHint,
  sfxPolicy,
  onLanguageHintChange,
  onSfxPolicyChange,
  onImportFolder,
  onImportArchive,
  onImportPdf,
  onImportImages,
  onOpenWebtoonSplit,
}: ImportMenuProps) {
  const [expanded, setExpanded] = useState(false);

  const pickFolder = async () => {
    setExpanded(false);
    const selected = await open({ directory: true, multiple: false, title: '选择漫画文件夹（只读引用）' });
    if (typeof selected === 'string') onImportFolder(selected);
  };

  const pickArchive = async () => {
    setExpanded(false);
    const selected = await open({
      multiple: false,
      title: '选择 ZIP / CBZ 漫画包（只读引用）',
      filters: [{ name: '漫画归档', extensions: ['zip', 'cbz'] }],
    });
    if (typeof selected === 'string') onImportArchive(selected);
  };

  const pickPdf = async () => {
    setExpanded(false);
    const selected = await open({
      multiple: false,
      title: '选择 PDF 漫画（只读引用）',
      filters: [{ name: 'PDF 文档', extensions: ['pdf'] }],
    });
    if (typeof selected === 'string') onImportPdf(selected);
  };

  const pickImages = async () => {
    setExpanded(false);
    const selected = await open({
      multiple: true,
      title: '选择多张漫画图片（只读引用）',
      filters: [{ name: '图片文件', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'avif', 'jxl'] }],
    });
    if (Array.isArray(selected) && selected.length > 0) {
      onImportImages(selected);
    }
  };

  return (
    <div className="relative">
      <Button variant="outline" disabled={busy} onClick={() => setExpanded((v) => !v)}>
        快速导入成书
        <ChevronDown className="h-3.5 w-3.5" />
      </Button>

      {expanded && (
        <div
          className="absolute right-0 z-30 mt-1.5 w-64 space-y-2 rounded-xl border border-[var(--border)] bg-[var(--surface)] p-3 text-xs shadow-xl"
          onMouseLeave={() => setExpanded(false)}
        >
          <div className="grid grid-cols-2 gap-1.5">
            <Select
              className="h-8 text-xs"
              value={languageHint}
              onChange={(e) => onLanguageHintChange(e.target.value as LanguageHint)}
              aria-label="导入语言预设"
            >
              <option value="auto">语言：自动</option>
              <option value="ja">日语</option>
              <option value="ko">韩语</option>
              <option value="en">英语</option>
            </Select>
            <Select
              className="h-8 text-xs"
              value={sfxPolicy}
              onChange={(e) => onSfxPolicyChange(e.target.value as SfxPolicy)}
              aria-label="导入拟声词策略"
            >
              <option value="skip">跳过拟声词</option>
              <option value="translate">翻译拟声词</option>
            </Select>
          </div>
          <div className="grid grid-cols-1 gap-1 border-t border-[var(--border)] pt-2">
            <Button size="sm" variant="ghost" className="justify-start" onClick={() => void pickFolder()}>
              <FolderOpen className="h-3.5 w-3.5" /> 导入文件夹成书 · 按目录分章
            </Button>
            <Button size="sm" variant="ghost" className="justify-start" onClick={() => void pickArchive()}>
              <FileArchive className="h-3.5 w-3.5" /> 导入 ZIP / CBZ 成书
            </Button>
            <Button size="sm" variant="ghost" className="justify-start" onClick={() => void pickPdf()}>
              <FileText className="h-3.5 w-3.5" /> 导入 PDF 成书
            </Button>
            <Button size="sm" variant="ghost" className="justify-start" onClick={() => void pickImages()}>
              <Images className="h-3.5 w-3.5" /> 导入零散多图成书
            </Button>
          </div>
          <div className="border-t border-[var(--border)] pt-2">
            <Button
              size="sm"
              variant="ghost"
              className="w-full justify-start text-[var(--accent)]"
              onClick={() => {
                setExpanded(false);
                onOpenWebtoonSplit();
              }}
            >
              <Scissors className="h-3.5 w-3.5" /> 条漫智能切图并导入
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}
