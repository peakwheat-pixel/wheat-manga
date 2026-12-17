import { useEffect, useState } from 'react';
import { AlertTriangle, FolderSearch } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { RelocateSourceModal, type RelocateTarget } from './RelocateSourceModal';
import { api } from '@/lib/tauri';
import type { BookSourceHealth } from '@/lib/tauri_relocate';
import type { BookSummary, ChapterSummary } from '@/lib/types';

interface BookSourceRelocateSectionProps {
  book: BookSummary;
  chapters: ChapterSummary[];
  busy: boolean;
  externalTarget: RelocateTarget | null;
  onClearExternalTarget: () => void;
  onMissingChaptersChange: (ids: Set<string>) => void;
  onReload: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function BookSourceRelocateSection({
  book, chapters, busy, externalTarget, onClearExternalTarget, onMissingChaptersChange, onReload, onNotify,
}: BookSourceRelocateSectionProps) {
  const [health, setHealth] = useState<BookSourceHealth | null>(null);
  const [modalTarget, setModalTarget] = useState<RelocateTarget | null>(null);

  const refreshHealth = async (bid: string) => {
    if (typeof api.inspectBookSources !== 'function') return;
    try {
      const res = await api.inspectBookSources(bid);
      setHealth(res);
      onMissingChaptersChange(new Set(res.missing_chapter_ids));
    } catch {
      setHealth(null);
      onMissingChaptersChange(new Set());
    }
  };

  useEffect(() => {
    setModalTarget(null);
    void refreshHealth(book.id);
  }, [book.id, book.source_path, chapters.length]);

  useEffect(() => {
    if (externalTarget) setModalTarget(externalTarget);
  }, [externalTarget]);

  const openBookRelocate = () => {
    setModalTarget({
      bookId: book.id,
      bookTitle: book.chinese_title || book.title,
      chapterId: null,
      sourceType: book.source_type,
      oldPath: health?.suggested_old_base || book.source_path,
    });
  };

  return (
    <>
      {health?.book_missing && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-300 bg-amber-50 px-3 py-2 text-xs text-amber-900">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 shrink-0 text-amber-600" />
            <span>
              检测到原文件路径已移动或失效（{health.missing_page_count} 页关联原图缺失），译文与擦除底图均完好。
            </span>
          </div>
          <Button size="sm" variant="primary" disabled={busy} onClick={openBookRelocate}>
            <FolderSearch className="h-3.5 w-3.5" />重新定位原文件
          </Button>
        </div>
      )}
      <RelocateSourceModal
        target={modalTarget}
        onClose={() => { setModalTarget(null); onClearExternalTarget(); }}
        onApplied={async (summary) => {
          await onReload();
          await refreshHealth(book.id);
          onNotify('info', summary);
        }}
        onNotify={onNotify}
      />
    </>
  );
}
