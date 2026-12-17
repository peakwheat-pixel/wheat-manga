import { useState } from 'react';
import { FolderTree, Wand2 } from 'lucide-react';
import { Button } from '@/components/ui/Button';
import { BatchChapterImportDialog } from './BatchChapterImportDialog';
import { OrganizeChaptersDialog } from './OrganizeChaptersDialog';
import type { BookSummary, ChapterSummary } from '@/lib/types';

interface ChapterBatchToolsProps {
  book: BookSummary;
  chapters: ChapterSummary[];
  busy: boolean;
  loadChapters: (bid: string) => Promise<void>;
  onRefreshBooks: () => Promise<void>;
  onNotify: (kind: 'info' | 'error', text: string) => void;
}

export function ChapterBatchTools({
  book, chapters, busy, loadChapters, onRefreshBooks, onNotify,
}: ChapterBatchToolsProps) {
  const [batchOpen, setBatchOpen] = useState(false);
  const [organizeOpen, setOrganizeOpen] = useState(false);

  return (
    <>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => setBatchOpen(true)} title="扫描整本根目录或多选多个章节文件夹/压缩包，自动区分已存在与新增">
        <FolderTree className="h-3.5 w-3.5" />批量导入多话
      </Button>
      {chapters.length > 0 && (
        <Button size="sm" variant="outline" disabled={busy} onClick={() => setOrganizeOpen(true)} title="自动识别卷/话/番外并规范软件内章节名与排序（不动硬盘原文件）">
          <Wand2 className="h-3.5 w-3.5" />整理章节名
        </Button>
      )}
      {batchOpen && (
        <BatchChapterImportDialog
          bookId={book.id}
          bookTitle={book.chinese_title || book.title}
          onClose={() => setBatchOpen(false)}
          onNotify={onNotify}
          onImported={async (msg) => {
            await loadChapters(book.id);
            await onRefreshBooks();
            onNotify('info', msg);
          }}
        />
      )}
      {organizeOpen && (
        <OrganizeChaptersDialog
          bookId={book.id}
          bookTitle={book.chinese_title || book.title}
          onClose={() => setOrganizeOpen(false)}
          onNotify={onNotify}
          onApplied={async (cnt) => {
            await loadChapters(book.id);
            await onRefreshBooks();
            onNotify('info', `已整理 ${cnt} 个章节的命名与排序（磁盘原文件未改动）`);
          }}
        />
      )}
    </>
  );
}
