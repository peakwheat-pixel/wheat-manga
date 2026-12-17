import { useEffect, useId, useRef, useState } from 'react';
import { Download } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { Select } from '@/components/ui/Input';
import { runBookExportPages, type ExportProgressState } from '@/lib/exportPipeline';
import { api } from '@/lib/tauri';
import { parseTypesetPolicy } from '@/lib/typesetPolicy';
import { setExporting as markExporting } from '@/lib/workbenchActivity';
import type { BookSummary, ExportFormat, ExportImageFormat, FontItem } from '@/lib/types';

interface ExportBookModalProps {
  open: boolean;
  book: BookSummary | null;
  onClose: () => void;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

/** 原生 <dialog> 所见即所得导出弹窗（遵循 modern-web-guidance: dialog） */
export function ExportBookModal({ open, book, onClose, onNotify }: ExportBookModalProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [exportFormat, setExportFormat] = useState<'zip' | 'chapter_zips' | 'pdf' | 'images'>('zip');
  const [splitByChapter, setSplitByChapter] = useState(true);
  const [imageFormat, setImageFormat] = useState<ExportImageFormat>('webp');
  const [includeText, setIncludeText] = useState(true);
  const [upscaleEnabled, setUpscaleEnabled] = useState(false);
  const [route, setRoute] = useState<Awaited<ReturnType<typeof api.previewUpscaler>> | null>(null);
  const [hint, setHint] = useState('');
  const [ack, setAck] = useState(false);
  const hasUpscaler = !!route;
  const blocked = upscaleEnabled && (!route || (!!route.origin && !ack));
  const [exporting, setExporting] = useState(false);
  const [progress, setProgress] = useState<ExportProgressState | null>(null);
  const [notice, setNotice] = useState('');
  const [fallback, setFallback] = useState<{ message: string; resolve: (accept: boolean) => void } | null>(null);
  const selecting = useRef(false);
  const cancelFlagRef = useRef(false);
  const sessionIdRef = useRef<string | null>(null);
  const abortPipelineRef = useRef<(() => void) | null>(null);

  // 封装阶段不再受页面循环里的取消标记约束，必须立即通知后端并中止在途 Worker / 请求与确认框
  const requestCancel = () => {
    cancelFlagRef.current = true;
    abortPipelineRef.current?.();
    fallback?.resolve(false);
    setFallback(null);
    setProgress((cur) => ({ text: '已请求中止，正在停止…', percent: cur?.percent ?? null }));
    const sid = sessionIdRef.current;
    if (sid) void api.cancelExportSession(sid).catch(() => undefined);
  };

  useEffect(() => {
    if (!exporting) return;
    const stop = () => {
      requestCancel();
      fallback?.resolve(false);
      setFallback(null);
    };
    window.addEventListener('desktop:stop-export', stop);
    return () => window.removeEventListener('desktop:stop-export', stop);
  }, [exporting, fallback]);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    let disposed = false;
    if (open) {
      if (!dlg.open) dlg.showModal();
      setNotice('');
      setProgress(null);
      setRoute(null);
      setAck(false);
      setUpscaleEnabled(false);
      setHint('正在检查超分模型…');
      void api.previewUpscaler().then((selected) => {
        if (!disposed) setRoute(selected);
      }).catch((err) => { if (!disposed) setHint(String(err)); });
    } else if (dlg.open) dlg.close();
    return () => { disposed = true; };
  }, [open, book?.id]);

  // 弹窗被卸载（页面重载、被切走）时取消还没结束的会话：后端的导出锁随会话释放，不会一直占着
  useEffect(() => () => {
    cancelFlagRef.current = true;
    abortPipelineRef.current?.();
    const sid = sessionIdRef.current;
    if (sid) void api.cancelExportSession(sid).catch(() => undefined);
  }, []);

  const handleClose = () => {
    const dlg = dialogRef.current;
    if (dlg) dlg.returnValue = '';
    if (!exporting) onClose();
  };

  const confirmFallback = async (message: string) => {
    if (cancelFlagRef.current) return false;
    const accepted = await new Promise<boolean>((resolve) => setFallback({ message, resolve }));
    setFallback(null);
    if (!accepted) cancelFlagRef.current = true;
    return accepted && !cancelFlagRef.current;
  };

  const runExport = async () => {
    if (!book || exporting || blocked || selecting.current) return;
    selecting.current = true;
    setNotice('');
    const isDirectoryTarget = exportFormat === 'images' || exportFormat === 'chapter_zips';
    const resolvedFormat: ExportFormat =
      exportFormat === 'zip' ? (splitByChapter ? 'zip' : 'zip_flat')
        : exportFormat === 'images' ? (splitByChapter ? 'images' : 'images_flat')
          : exportFormat;
    const ext = exportFormat === 'pdf' ? 'pdf' : 'zip';
    let picked: Awaited<ReturnType<typeof api.pickExportTarget>>;
    try {
      picked = await api.pickExportTarget({
        title: exportFormat === 'chapter_zips' ? '选择分话 ZIP 的保存位置'
          : isDirectoryTarget ? '选择图片导出的保存位置' : `导出 ${book.title}`,
        defaultFileName: isDirectoryTarget ? book.title : `${book.title}.${ext}`,
        filterName: exportFormat === 'pdf' ? '双层可检索 PDF' : 'ZIP 压缩包',
        filterExts: [ext],
        imageDirectory: isDirectoryTarget,
        directoryPrefix: exportFormat === 'chapter_zips' ? 'ZIP分话' : '图片',
      });
    } catch (err) { setNotice(String(err)); return; }
    finally { selecting.current = false; }
    if (!picked || !dialogRef.current?.open) return;

    setExporting(true);
    markExporting(true);
    cancelFlagRef.current = false;
    let sessionId: string | null = null;
    try {
      setProgress({ text: '正在校验目标位置与准备字体…', percent: 0 });
      const upscaleActive = upscaleEnabled && hasUpscaler;
      sessionId = await api.beginExportSession({
        book_id: book.id, export_format: resolvedFormat, image_format: imageFormat,
        upscale_enabled: upscaleActive, include_text: includeText,
      }, picked.token);
      sessionIdRef.current = sessionId;
      if (cancelFlagRef.current) throw new Error('导出已取消');
      const [pages, fonts, settingsMap] = await Promise.all([api.listBookPages(book.id), api.listFonts(), api.getSettingsMap()]);
      const typesetPolicy = parseTypesetPolicy(settingsMap);
      if (!pages.length) throw new Error('当前书籍没有任何可导出页面');
      const missing = pages.filter((p) => !p.clean_image_path || p.clean_file_missing);
      const confirmed = new Set<string>();
      const overlapHint = includeText ? '译文可能与原文重叠。' : '';
      if (missing.length) {
        const numbers = missing.slice(0, 20).map((p) => p.page_index + 1).join('、');
        const message = `有 ${missing.length} 页缺少擦除底图（第 ${numbers}${missing.length > 20 ? ' 等' : ''} 页），将使用含原文的原图。${overlapHint}是否继续？`;
        if (!await confirmFallback(message)) throw new Error('导出已取消');
        for (const p of missing) confirmed.add(p.id);
      }

      await runBookExportPages({
        sessionId, pages, fonts: fonts as FontItem[], exportFormat: resolvedFormat, imageFormat,
        includeText, upscaleActive, upscaleFingerprint: route?.fingerprint, typesetPolicy,
        confirmedRawIds: confirmed, isCancelled: () => cancelFlagRef.current, confirmFallback,
        onProgress: setProgress, onRegisterAbort: (fn) => { abortPipelineRef.current = fn; },
      });
      if (cancelFlagRef.current) throw new Error('导出已取消');

      setProgress({
        text: exportFormat === 'chapter_zips' ? '正在按话生成独立 ZIP…'
          : exportFormat === 'images' ? '正在保存图片…'
            : exportFormat === 'pdf' ? '正在生成可检索 PDF…' : '正在封装 ZIP…',
        percent: 100,
      });
      const res = await api.finalizeExportSession(sessionId);
      sessionId = null;
      sessionIdRef.current = null;
      onNotify('info', `导出完成（${res.page_count} 页，${(res.total_bytes / 1024 / 1024).toFixed(2)} MB）：${picked.fileName}`);
      onClose();
    } catch (err) {
      if (sessionId) await api.cancelExportSession(sessionId).catch(() => undefined);
      const message = cancelFlagRef.current ? '导出已取消' : String(err);
      setNotice(message);
      onNotify(cancelFlagRef.current ? 'info' : 'error', message);
    } finally {
      sessionIdRef.current = null;
      setExporting(false);
      markExporting(false);
      setProgress(null);
    }
  };

  return (
    <dialog
      data-help-topic="p11"
      ref={dialogRef}
      aria-labelledby={titleId}
      onCancel={(e) => { if (e.target === e.currentTarget && exporting) e.preventDefault(); }}
      onClose={(e) => { if (e.target === e.currentTarget) handleClose(); }}
      className="m-auto w-[calc(100%_-_2rem)] max-w-md rounded-xl border border-[var(--border)] bg-[var(--surface)] p-6 text-[var(--ink)] shadow-xl"
    >
      <h1 id={titleId} className="text-base font-semibold text-[var(--ink)]">
        所见即所得导出 · {book?.title ?? ''}
      </h1>

      <div className="mt-4 space-y-3 text-xs">
        <label className="block space-y-1">
          <span className="block font-medium text-[var(--ink-secondary)]">导出文件格式</span>
          <Select className="w-full" disabled={exporting} value={exportFormat} onChange={(e) => setExportFormat(e.target.value as 'zip' | 'chapter_zips' | 'pdf' | 'images')}>
            <option value="zip">单图打包 ZIP 归档（默认按话分文件夹）</option>
            <option value="chapter_zips">按话拆分多个独立 ZIP（每话一包，存入文件夹）</option>
            <option value="images">独立图片（逐页保存到文件夹）</option>
            <option value="pdf">双层可检索 PDF（含透明中文检索层）</option>
          </Select>
          {exportFormat === 'chapter_zips' && (
            <span className="block text-[var(--ink-muted)]">在所选位置新建「ZIP分话 - 书名」文件夹，按章节各生成一个独立 ZIP。</span>
          )}
          {exportFormat === 'images' && (
            <span className="block text-[var(--ink-muted)]">在所选位置新建「图片 - 书名」文件夹，按页码保存。</span>
          )}
        </label>

        {(exportFormat === 'zip' || exportFormat === 'images') && (
          <label className="flex items-center gap-2 cursor-pointer">
            <input type="checkbox" disabled={exporting} checked={splitByChapter} onChange={(e) => setSplitByChapter(e.target.checked)} />
            <span>按章节分文件夹存放（多话书籍按「01 - 章节名/」分目录）</span>
          </label>
        )}

        <label className="block space-y-1">
          <span className="block font-medium text-[var(--ink-secondary)]">图像编码质量</span>
          <Select className="w-full" disabled={exporting} value={imageFormat} onChange={(e) => setImageFormat(e.target.value as ExportImageFormat)}>
            <option value="webp">WebP（q=90，高画质小体积推荐）</option>
            <option value="jpeg">JPEG（q=92，高兼容高质量）</option>
            <option value="png">PNG（无损像素归档）</option>
          </Select>
        </label>

        <label className="flex items-center gap-2 cursor-pointer">
          <input type="checkbox" disabled={exporting} checked={includeText} onChange={(e) => setIncludeText(e.target.checked)} />
          <span>叠加译文排版层（关闭则仅导出纯净擦除底图）</span>
        </label>

        <label className={`flex items-center gap-2 ${hasUpscaler ? 'cursor-pointer' : 'opacity-50'}`}>
          <input type="checkbox" disabled={exporting || !hasUpscaler} checked={upscaleEnabled && hasUpscaler} onChange={(e) => { setAck(false); setUpscaleEnabled(e.target.checked); }} />
          <span>启用超分模型放大（{route?.id ?? hint}）</span>
        </label>
        {upscaleEnabled && route?.origin && (
          <div className="rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-[11px] text-amber-800">
            <label className="break-all">
              <input type="checkbox" disabled={exporting} checked={ack} onChange={(e) => setAck(e.target.checked)} />
              同意本次导出将每页图像发送至 {route.origin} 进行超分
            </label>
          </div>
        )}
        {upscaleEnabled && hasUpscaler && imageFormat === 'webp' && (
          <div className="rounded-md border border-amber-300 bg-amber-50 px-3 py-1.5 text-[11px] text-amber-800">
            启用超分时 WebP 将采用无损编码（体积较大），如需更小体积建议改选 JPEG (q=92)。
          </div>
        )}

        {notice && <p role="status" className="break-all">{notice}</p>}
        {progress && (
          <div className="space-y-1.5 rounded-md border border-blue-200 bg-[var(--accent-soft)] px-3 py-2 text-[var(--accent)]">
            <div className="flex items-center justify-between gap-2">
              <span className="truncate">{progress.text}</span>
              {progress.percent !== null && (
                <span className="shrink-0 font-mono text-[11px] tabular-nums">{progress.percent}%</span>
              )}
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-blue-200/70">
              <div
                className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-150"
                style={{ width: `${progress.percent ?? 0}%` }}
              />
            </div>
          </div>
        )}
      </div>

      <div className="mt-5 flex justify-end gap-2">
        {exporting ? (
          <Button type="button" variant="danger" onClick={requestCancel}>中止导出</Button>
        ) : (
          <Button type="button" variant="outline" autoFocus onClick={onClose}>取消</Button>
        )}
        <Button type="button" variant="primary" disabled={exporting || !book || blocked} onClick={() => void runExport()}>
          <Download className="h-3.5 w-3.5" />选择路径并导出
        </Button>
      </div>
      <ConfirmDialog open={fallback !== null} title="部分页面将使用原图" description={fallback?.message ?? ''}
        destructive confirmLabel="使用原图继续" onConfirm={() => fallback?.resolve(true)} onCancel={() => fallback?.resolve(false)} />
    </dialog>
  );
}
