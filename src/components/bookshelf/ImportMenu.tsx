import { FileArchive, FileText, FolderOpen, Images } from 'lucide-react';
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
}: ImportMenuProps) {
  const pickFolder = async () => {
    const selected = await open({ directory: true, multiple: false, title: '选择漫画文件夹（只读引用）' });
    if (typeof selected === 'string') onImportFolder(selected);
  };

  const pickArchive = async () => {
    const selected = await open({
      multiple: false,
      title: '选择 ZIP / CBZ 漫画包（只读引用）',
      filters: [{ name: '漫画归档', extensions: ['zip', 'cbz'] }],
    });
    if (typeof selected === 'string') onImportArchive(selected);
  };

  const pickPdf = async () => {
    const selected = await open({
      multiple: false,
      title: '选择 PDF 漫画（只读引用）',
      filters: [{ name: 'PDF 文档', extensions: ['pdf'] }],
    });
    if (typeof selected === 'string') onImportPdf(selected);
  };

  const pickImages = async () => {
    const selected = await open({
      multiple: true,
      title: '选择多张漫画图片（只读引用）',
      filters: [{ name: '图片文件', extensions: ['png', 'jpg', 'jpeg', 'webp', 'bmp', 'avif'] }],
    });
    if (Array.isArray(selected) && selected.length > 0) {
      onImportImages(selected);
    }
  };

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select
        value={languageHint}
        onChange={(e) => onLanguageHintChange(e.target.value as LanguageHint)}
        aria-label="导入语言预设"
      >
        <option value="auto">语言：自动识别</option>
        <option value="ja">语言：日语</option>
        <option value="ko">语言：韩语</option>
      </Select>

      <Select
        value={sfxPolicy}
        onChange={(e) => onSfxPolicyChange(e.target.value as SfxPolicy)}
        aria-label="导入拟声词策略"
      >
        <option value="skip">拟声词：默认跳过</option>
        <option value="translate">拟声词：一并翻译</option>
      </Select>

      <Button variant="primary" disabled={busy} onClick={pickFolder}>
        <FolderOpen className="h-4 w-4" />
        导入文件夹
      </Button>
      <Button variant="outline" disabled={busy} onClick={pickArchive}>
        <FileArchive className="h-4 w-4" />
        ZIP / CBZ
      </Button>
      <Button variant="outline" disabled={busy} onClick={pickPdf}>
        <FileText className="h-4 w-4" />
        PDF
      </Button>
      <Button variant="outline" disabled={busy} onClick={pickImages}>
        <Images className="h-4 w-4" />
        零散多图
      </Button>
    </div>
  );
}
