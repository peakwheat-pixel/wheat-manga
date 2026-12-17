import { useEffect, useId, useRef, useState } from 'react';
import { Download } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { ConfirmDialog } from '@/components/ui/ConfirmDialog';
import { ExportOptionsFields, type ExportUiFormat } from '@/components/export/ExportOptionsFields';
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
  const [exportFormat, setExportFormat] = useState<ExportUiFormat>('archive');
  const [useCbz, setUseCbz] = useState(true);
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
    const isDirectoryTarget = exportFormat === 'images' || exportFormat === 'chapter_archives';
    const resolvedFormat: ExportFormat =
      exportFormat === 'archive'
        ? (useCbz ? (splitByChapter ? 'cbz' : 'cbz_flat') : (splitByChapter ? 'zip' : 'zip_flat'))
        : exportFormat === 'chapter_archives'
          ? (useCbz ? 'chapter_cbzs' : 'chapter_zips')
          : exportFormat === 'images'
            ? (splitByChapter ? 'images' : 'images_flat')
            : 'pdf';
    const effectiveImageFormat: ExportImageFormat = exportFormat === 'pdf' ? 'jpeg' : imageFormat;
    const ext = exportFormat === 'pdf' ? 'pdf' : useCbz ? 'cbz' : 'zip';
    const archiveLabel = useCbz ? 'CBZ' : 'ZIP';
    let picked: Awaited<ReturnType<typeof api.pickExportTarget>>;
    try {
      picked = await api.pickExportTarget({
        title: exportFormat === 'chapter_archives' ? `选择分话 ${archiveLabel} 的保存位置`
          : isDirectoryTarget ? '选择图片导出的保存位置' : `导出 ${book.title}`,
        defaultFileName: isDirectoryTarget ? book.title : `${book.title}.${ext}`,
        filterName: exportFormat === 'pdf' ? '双层可检索 PDF' : useCbz ? 'CBZ 漫画归档' : 'ZIP 压缩包',
        filterExts: [ext],
        imageDirectory: isDirectoryTarget,
        directoryPrefix: exportFormat === 'chapter_archives' ? `${archiveLabel}分话` : '图片',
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
        book_id: book.id, export_format: resolvedFormat, image_format: effectiveImageFormat,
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
        sessionId, pages, fonts: fonts as FontItem[], exportFormat: resolvedFormat, imageFormat: effectiveImageFormat,
        includeText, upscaleActive, upscaleFingerprint: route?.fingerprint, typesetPolicy,
        confirmedRawIds: confirmed, isCancelled: () => cancelFlagRef.current, confirmFallback,
        onProgress: setProgress, onRegisterAbort: (fn) => { abortPipelineRef.current = fn; },
      });
      if (cancelFlagRef.current) throw new Error('导出已取消');

      setProgress({
        text: exportFormat === 'chapter_archives' ? `正在按话生成独立 ${archiveLabel}…`
          : exportFormat === 'images' ? '正在保存图片…'
            : exportFormat === 'pdf' ? '正在生成可检索 PDF…' : `正在封装 ${archiveLabel}…`,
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
        <ExportOptionsFields
          exporting={exporting}
          exportFormat={exportFormat}
          onExportFormatChange={setExportFormat}
          useCbz={useCbz}
          onUseCbzChange={setUseCbz}
          splitByChapter={splitByChapter}
          onSplitByChapterChange={setSplitByChapter}
          imageFormat={imageFormat}
          onImageFormatChange={setImageFormat}
          includeText={includeText}
          onIncludeTextChange={setIncludeText}
          upscaleEnabled={upscaleEnabled}
          onUpscaleEnabledChange={setUpscaleEnabled}
          hasUpscaler={hasUpscaler}
          route={route}
          hint={hint}
          ack={ack}
          onAckChange={setAck}
        />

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
