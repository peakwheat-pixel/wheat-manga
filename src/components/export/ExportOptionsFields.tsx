import { Select } from '@/components/ui/Input';
import type { ExportImageFormat } from '@/lib/types';

export type ExportUiFormat = 'archive' | 'chapter_archives' | 'images' | 'pdf';

export interface UpscalerRouteInfo {
  id: string;
  origin: string | null;
  fingerprint: string;
}

interface ExportOptionsFieldsProps {
  exporting: boolean;
  exportFormat: ExportUiFormat;
  onExportFormatChange: (fmt: ExportUiFormat) => void;
  useCbz: boolean;
  onUseCbzChange: (v: boolean) => void;
  splitByChapter: boolean;
  onSplitByChapterChange: (v: boolean) => void;
  imageFormat: ExportImageFormat;
  onImageFormatChange: (fmt: ExportImageFormat) => void;
  includeText: boolean;
  onIncludeTextChange: (v: boolean) => void;
  upscaleEnabled: boolean;
  onUpscaleEnabledChange: (v: boolean) => void;
  hasUpscaler: boolean;
  route: UpscalerRouteInfo | null;
  hint: string;
  ack: boolean;
  onAckChange: (v: boolean) => void;
}

export function ExportOptionsFields({
  exporting,
  exportFormat,
  onExportFormatChange,
  useCbz,
  onUseCbzChange,
  splitByChapter,
  onSplitByChapterChange,
  imageFormat,
  onImageFormatChange,
  includeText,
  onIncludeTextChange,
  upscaleEnabled,
  onUpscaleEnabledChange,
  hasUpscaler,
  route,
  hint,
  ack,
  onAckChange,
}: ExportOptionsFieldsProps) {
  const isArchive = exportFormat === 'archive' || exportFormat === 'chapter_archives';
  const isPdf = exportFormat === 'pdf';
  const displayedImageFormat: ExportImageFormat = isPdf ? 'jpeg' : imageFormat;

  return (
    <>
      <label className="block space-y-1">
        <span className="block font-medium text-[var(--ink-secondary)]">导出文件格式</span>
        <Select
          className="w-full"
          disabled={exporting}
          value={exportFormat}
          onChange={(e) => onExportFormatChange(e.target.value as ExportUiFormat)}
        >
          <option value="archive">单图打包归档（CBZ / ZIP，默认按话分目录）</option>
          <option value="chapter_archives">按话拆分独立归档（每话一包，存入文件夹）</option>
          <option value="images">独立图片（逐页保存到文件夹）</option>
          <option value="pdf">双层可检索 PDF（含透明中文检索层）</option>
        </Select>
        {exportFormat === 'chapter_archives' && (
          <span className="block text-[var(--ink-muted)]">
            在所选位置新建「{useCbz ? 'CBZ分话' : 'ZIP分话'} - 书名」文件夹，按章节各生成一个独立归档。
          </span>
        )}
        {exportFormat === 'images' && (
          <span className="block text-[var(--ink-muted)]">在所选位置新建「图片 - 书名」文件夹，按页码保存。</span>
        )}
      </label>

      {isArchive && (
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            disabled={exporting}
            checked={useCbz}
            onChange={(e) => onUseCbzChange(e.target.checked)}
          />
          <span>使用漫画标准 .cbz 格式（自动写入 ComicInfo.xml 元数据，推荐）</span>
        </label>
      )}

      {(exportFormat === 'archive' || exportFormat === 'images') && (
        <label className="flex items-center gap-2 cursor-pointer">
          <input
            type="checkbox"
            disabled={exporting}
            checked={splitByChapter}
            onChange={(e) => onSplitByChapterChange(e.target.checked)}
          />
          <span>按章节分文件夹存放（多话书籍按「01 - 章节名/」分目录）</span>
        </label>
      )}

      <label className="block space-y-1">
        <span className="block font-medium text-[var(--ink-secondary)]">图像编码质量</span>
        <Select
          className="w-full"
          disabled={exporting || isPdf}
          value={displayedImageFormat}
          onChange={(e) => onImageFormatChange(e.target.value as ExportImageFormat)}
        >
          <option value="webp">WebP（q=90，高画质小体积推荐）</option>
          <option value="webp_lossless">WebP（无损归档，全平台兼容）</option>
          <option value="jxl">JPEG XL（高画质有损 VarDCT，网点/文字最锐利）</option>
          <option value="jxl_lossless">JPEG XL（无损归档，比无损 WebP 更小且更快）</option>
          <option value="jpeg">JPEG（q=92，高兼容高质量 / PDF 直通）</option>
          <option value="png">PNG（无损像素归档）</option>
        </Select>
        {isPdf && (
          <span className="block text-[var(--ink-muted)]">
            双层 PDF 内部统一嵌入 JPEG 图像流，已自动锁定为 JPEG (q=92) 零转码直通。
          </span>
        )}
        {!isPdf && (imageFormat === 'jxl' || imageFormat === 'jxl_lossless') && (
          <span className="block text-[var(--ink-muted)]">
            JPEG XL 适合本软件及 Mihon / Komga / Kavita 等现代阅读器；老旧阅读器建议选 WebP。
          </span>
        )}
      </label>

      <label className="flex items-center gap-2 cursor-pointer">
        <input
          type="checkbox"
          disabled={exporting}
          checked={includeText}
          onChange={(e) => onIncludeTextChange(e.target.checked)}
        />
        <span>叠加译文排版层（关闭则仅导出纯净擦除底图）</span>
      </label>

      <label className={`flex items-center gap-2 ${hasUpscaler ? 'cursor-pointer' : 'opacity-50'}`}>
        <input
          type="checkbox"
          disabled={exporting || !hasUpscaler}
          checked={upscaleEnabled && hasUpscaler}
          onChange={(e) => {
            onAckChange(false);
            onUpscaleEnabledChange(e.target.checked);
          }}
        />
        <span>启用超分模型放大（{route?.id ?? hint}）</span>
      </label>

      {upscaleEnabled && route?.origin && (
        <div className="rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-[11px] text-amber-800">
          <label className="break-all">
            <input
              type="checkbox"
              disabled={exporting}
              checked={ack}
              onChange={(e) => onAckChange(e.target.checked)}
            />
            同意本次导出将每页图像发送至 {route.origin} 进行超分
          </label>
        </div>
      )}
    </>
  );
}
